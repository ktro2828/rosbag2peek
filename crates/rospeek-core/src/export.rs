use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

use crate::{BagReader, RosPeekResult, try_decode_csv, try_decode_json};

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

/// Decodes messages of a topic and writes them to a file.
///
/// The file is created only after decoding succeeds.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode.
/// * `format` - The format of the file.
/// * `path` - The path to the file, which is overwritten if it exists.
/// * `since` - The start time to decode messages from.
/// * `until` - The end time to decode messages to.
/// * `limit` - Optional maximum number of messages to decode.
/// * `offset` - Optional number of messages to skip after filtering.
#[allow(clippy::too_many_arguments)]
pub fn export_topic(
    reader: &dyn BagReader,
    topic: &str,
    format: ExportFormat,
    path: &Path,
    since: Option<u64>,
    until: Option<u64>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> RosPeekResult<()> {
    match format {
        ExportFormat::Json => {
            let values = try_decode_json(reader, topic, since, until, limit, offset)?;
            // serde_json writes each token separately, so buffering is necessary
            let mut writer = BufWriter::new(File::create(path)?);
            serde_json::to_writer_pretty(&mut writer, &values)?;
            writer.flush()?;
        }
        ExportFormat::Csv => {
            let (columns, rows) = try_decode_csv(reader, topic, since, until, limit, offset)?;
            let mut writer = csv::Writer::from_path(path)?;
            writer.write_record(columns)?;
            for row in rows {
                writer.write_record(row)?;
            }
            writer.flush()?;
        }
    }
    Ok(())
}
