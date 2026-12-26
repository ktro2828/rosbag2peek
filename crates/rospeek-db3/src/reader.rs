use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::ControlFlow,
    path::Path,
};

use anyhow::anyhow;
use rospeek_core::{
    BagReader, DefinitionEncoding, MessageDefinition, MessageInfo, MessageVisitor, RawMessage,
    RosPeekResult, StampReader, Topic, ns_to_iso,
    reader::{BagStats, StorageType},
    size_gb, to_duration_sec,
};
use rusqlite::{
    Connection, MAIN_DB, OpenFlags, OptionalExtension, Row, blob::Blob, params_from_iter,
    types::Value as SqlValue,
};

pub struct Db3Reader {
    connection: rusqlite::Connection,
    stats: BagStats,
}

impl Db3Reader {
    /// Converts columns of all messages in the order of time, and groups the results by the topic
    /// name. The index of the columns starts from 1.
    fn map_messages<T>(
        &self,
        columns: &str,
        convert: impl Fn(&Row) -> rusqlite::Result<T>,
    ) -> RosPeekResult<HashMap<String, Vec<T>>> {
        let mut statement = self.connection.prepare(&format!(
            r#"SELECT t.name, {columns} FROM messages m
                    JOIN topics t ON t.id = m.topic_id
                    ORDER BY m.timestamp ASC, m.rowid ASC"#
        ))?;
        let mut rows = statement.query([])?;

        let mut topics = HashMap::<String, Vec<T>>::new();
        while let Some(row) = rows.next()? {
            let topic = row.get_ref(0)?.as_str()?;
            let value = convert(row)?;
            if let Some(values) = topics.get_mut(topic) {
                values.push(value);
            } else {
                topics.insert(topic.to_string(), vec![value]);
            }
        }
        Ok(topics)
    }
}

impl BagReader for Db3Reader {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self>
    where
        Self: Sized,
    {
        // SQLite creates an empty database by default if the file does not exist
        let flags = OpenFlags::default() - OpenFlags::SQLITE_OPEN_CREATE;
        let connection = Connection::open_with_flags(path.as_ref(), flags)?;

        let (start_ns, end_ns) = connection.query_row(
            "SELECT COALESCE(MIN(timestamp), 0), COALESCE(MAX(timestamp), 0) FROM messages",
            [],
            |r| {
                let start_ns: u64 = r.get(0)?;
                let end_ns: u64 = r.get(1)?;
                Ok((start_ns, end_ns))
            },
        )?;

        let stats = BagStats {
            path: path.as_ref().display().to_string(),
            size_bytes: size_gb(path.as_ref()),
            storage_type: StorageType::Sqlite3,
            duration_sec: to_duration_sec(start_ns, end_ns),
            start_time: ns_to_iso(start_ns),
            end_time: ns_to_iso(end_ns),
            start_ns,
            end_ns,
        };

        Ok(Self { connection, stats })
    }

    fn stats(&self) -> &BagStats {
        &self.stats
    }

    fn topics(&self) -> RosPeekResult<Vec<rospeek_core::Topic>> {
        let mut statement = self
            .connection
            .prepare(
                r#"SELECT t.id, t.name, t.type, COUNT(m.id) AS message_count, t.serialization_format, t.offered_qos_profiles
                        FROM topics t
                        LEFT JOIN messages m ON t.id = m.topic_id
                        GROUP BY t.id
                        ORDER BY t.name"#,
            )?;

        let rows = statement.query_map([], |row| {
            Ok(Topic {
                id: row.get(0)?,
                name: row.get(1)?,
                type_name: row.get(2)?,
                count: row.get(3)?,
                serialization_format: row.get(4)?,
                offered_qos_profiles: row.get(5)?,
            })
        })?;

        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn message_definition(&self, type_name: &str) -> RosPeekResult<Option<MessageDefinition>> {
        // bags recorded by ROS 2 Humble or older do not have this table
        if !self.connection.table_exists(None, "message_definitions")? {
            return Ok(None);
        }

        let row: Option<(String, String)> = self
            .connection
            .query_row(
                r#"SELECT encoding, encoded_message_definition FROM message_definitions
                        WHERE topic_type = ?1 AND encoded_message_definition != ''
                        ORDER BY id LIMIT 1"#,
                [type_name],
                |row| {
                    // comments in the definition are not guaranteed to be valid UTF-8
                    let text = String::from_utf8_lossy(row.get_ref(1)?.as_bytes()?).into_owned();
                    Ok((row.get(0)?, text))
                },
            )
            .optional()?;

        Ok(row.and_then(|(encoding, text)| {
            Some(MessageDefinition {
                type_name: type_name.to_string(),
                encoding: DefinitionEncoding::from_name(&encoding)?,
                text,
            })
        }))
    }

    fn read_messages(&self, topic_name: &str) -> RosPeekResult<Vec<rospeek_core::RawMessage>> {
        self.read_messages_range(topic_name, None, None, None, None)
    }

    fn read_timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>> {
        self.map_messages("m.timestamp", |row| row.get(1))
    }

    fn read_message_infos(
        &self,
        with_stamps: bool,
    ) -> RosPeekResult<HashMap<String, Vec<MessageInfo>>> {
        let stamps = match with_stamps {
            true => StampReader::new(self)?,
            false => StampReader::default(),
        };
        // functions such as SUBSTR read the whole data, which is slow for large messages
        let blob = RefCell::new(None);
        let read_head = |row_id: i64| {
            let mut blob = blob.borrow_mut();
            let blob = match blob.as_mut() {
                Some(blob) => {
                    Blob::reopen(blob, row_id)?;
                    blob
                }
                None => blob.insert(
                    self.connection
                        .blob_open(MAIN_DB, "messages", "data", row_id, true)?,
                ),
            };
            let mut head = vec![0; StampReader::HEAD_SIZE];
            let size = blob.read_at(&mut head, 0)?;
            head.truncate(size);
            Ok::<_, rusqlite::Error>(head)
        };

        // SQLite returns the length without reading the data
        self.map_messages("m.timestamp, LENGTH(m.data), m.rowid", |row| {
            let topic = row.get_ref(0)?.as_str()?;
            Ok(MessageInfo {
                log_time: row.get(1)?,
                size: row.get(2)?,
                stamp: stamps.read(topic, || read_head(row.get(3)?))?,
            })
        })
    }

    fn visit_messages(
        &self,
        topic_names: &[&str],
        start_ns: Option<u64>,
        end_ns: Option<u64>,
        visit: &mut MessageVisitor,
    ) -> RosPeekResult<ControlFlow<()>> {
        let mut statement = self.connection.prepare(
            r#"SELECT t.name, m.timestamp, m.data FROM messages m
                    JOIN topics t ON t.id = m.topic_id
                    WHERE m.timestamp BETWEEN ?1 AND ?2
                    ORDER BY m.timestamp ASC, m.rowid ASC"#,
        )?;
        // timestamps are signed in SQLite
        let to_signed = |time: u64| i64::try_from(time).unwrap_or(i64::MAX);
        let mut rows = statement.query([
            start_ns.map_or(i64::MIN, to_signed),
            end_ns.map_or(i64::MAX, to_signed),
        ])?;
        let topic_names: HashSet<_> = topic_names.iter().copied().collect();
        while let Some(row) = rows.next()? {
            let topic = row.get_ref(0)?.as_str()?;
            // the data is not read until it is necessary
            if topic_names.contains(topic)
                && visit(topic, row.get(1)?, row.get_ref(2)?.as_blob()?).is_break()
            {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn read_messages_range(
        &self,
        topic_name: &str,
        start_ns: Option<u64>,
        end_ns: Option<u64>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> RosPeekResult<Vec<rospeek_core::RawMessage>> {
        let topic_id: u16 = self
            .connection
            .query_row(
                "SELECT id FROM topics WHERE name = ?1",
                [topic_name],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("Topic not found: {topic_name}"))?;

        let mut sql = String::from("SELECT timestamp, data FROM messages WHERE topic_id = ?");
        let mut params: Vec<SqlValue> = vec![SqlValue::from(topic_id as i64)];

        if let Some(start) = start_ns {
            sql.push_str(" AND timestamp >= ?");
            params.push(SqlValue::from(start as i64));
        }
        if let Some(end) = end_ns {
            sql.push_str(" AND timestamp <= ?");
            params.push(SqlValue::from(end as i64));
        }

        // the order of the same timestamps must not depend on the query, since it is used for paging
        sql.push_str(" ORDER BY timestamp ASC, rowid ASC");

        let mut has_limit = false;
        if let Some(limit) = limit {
            sql.push_str(" LIMIT ?");
            params.push(SqlValue::from(limit as i64));
            has_limit = true;
        }
        if let Some(offset) = offset {
            if !has_limit {
                sql.push_str(" LIMIT -1");
            }
            sql.push_str(" OFFSET ?");
            params.push(SqlValue::from(offset as i64));
        }

        let mut statement = self.connection.prepare(&sql)?;

        let rows = statement.query_map(params_from_iter(params), |row| {
            Ok(RawMessage {
                timestamp: row.get(0)?,
                topic_id,
                data: row.get(1)?,
            })
        })?;

        Ok(rows.collect::<Result<_, _>>()?)
    }
}
