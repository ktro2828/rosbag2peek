use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

use anyhow::Context;

use crate::{BagReader, Query, RosPeekResult, try_decode_csv, try_decode_json};

/// File format to export decoded messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Json,
    Csv,
}

impl ExportFormat {
    /// Returns the file extension without the dot.
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }

    /// Returns the format for the extension of the path, or `None` if it is unsupported.
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        [Self::Json, Self::Csv]
            .into_iter()
            .find(|format| extension.eq_ignore_ascii_case(format.extension()))
    }

    /// Returns the default file name for a topic, such as `foo.bar.json` for `/foo/bar`.
    ///
    /// # Examples
    /// ```
    /// use rospeek_core::ExportFormat;
    ///
    /// assert_eq!(ExportFormat::Json.file_name("/foo/bar"), "foo.bar.json");
    /// ```
    pub fn file_name(&self, topic: &str) -> String {
        let name = topic.trim_start_matches('/').replace('/', ".");
        format!("{name}.{}", self.extension())
    }
}

/// Decodes messages of a topic and writes them to a file. Returns the number of messages.
///
/// The file is created only after decoding succeeds.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode.
/// * `format` - The format of the file.
/// * `path` - The path to the file, which is overwritten if it exists.
/// * `query` - The messages and fields to decode.
pub fn export_topic(
    reader: &dyn BagReader,
    topic: &str,
    format: ExportFormat,
    path: &Path,
    query: &Query,
) -> RosPeekResult<usize> {
    write_decoded(reader, topic, format, query, || {
        let file =
            File::create(path).with_context(|| format!("failed to create {}", path.display()))?;
        Ok(BufWriter::new(file))
    })
}

/// Decodes messages of a topic and writes them, such as to stdout. Returns the number of messages.
///
/// Nothing is written if decoding fails.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode.
/// * `format` - The format of the output.
/// * `writer` - The destination, which should be buffered.
/// * `query` - The messages and fields to decode.
pub fn write_topic(
    reader: &dyn BagReader,
    topic: &str,
    format: ExportFormat,
    writer: impl Write,
    query: &Query,
) -> RosPeekResult<usize> {
    write_decoded(reader, topic, format, query, || Ok(writer))
}

/// Opens the destination only after decoding succeeds.
fn write_decoded<W: Write>(
    reader: &dyn BagReader,
    topic: &str,
    format: ExportFormat,
    query: &Query,
    open: impl FnOnce() -> RosPeekResult<W>,
) -> RosPeekResult<usize> {
    let count = match format {
        ExportFormat::Json => {
            let values = try_decode_json(reader, topic, query)?;
            let mut writer = open()?;
            serde_json::to_writer_pretty(&mut writer, &values)?;
            writer.flush()?;
            values.len()
        }
        ExportFormat::Csv => {
            let (columns, rows) = try_decode_csv(reader, topic, query)?;
            let mut writer = csv::Writer::from_writer(open()?);
            // columns are unknown without messages, and an empty record is not an empty line
            if !columns.is_empty() {
                writer.write_record(columns)?;
            }
            for row in &rows {
                writer.write_record(row)?;
            }
            writer.flush()?;
            rows.len()
        }
    };
    Ok(count)
}
