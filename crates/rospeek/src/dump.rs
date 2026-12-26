use std::{
    io::{self, BufWriter, ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::bail;
use rospeek_core::{BagReader, ExportFormat, Query, RosPeekResult, export_topic, write_topic};

use crate::{command::DumpFormat, report};

impl From<DumpFormat> for ExportFormat {
    fn from(format: DumpFormat) -> Self {
        match format {
            DumpFormat::Json => Self::Json,
            DumpFormat::Csv => Self::Csv,
        }
    }
}

/// Decode messages of a topic, and write them into a file or stdout.
///
/// # Arguments
/// * `format` - The format, or `None` to choose it by the extension of the output.
/// * `output` - The path to the file, `-` for stdout, or `None` to name the file after the topic.
pub(crate) fn dump(
    reader: &dyn BagReader,
    topic: &str,
    format: Option<ExportFormat>,
    output: Option<PathBuf>,
    query: &Query,
) -> RosPeekResult<()> {
    let format = format
        .or_else(|| ExportFormat::from_path(output.as_deref()?))
        .unwrap_or(ExportFormat::Json);
    let path = output.unwrap_or_else(|| format.file_name(topic).into());
    if path == Path::new("-") {
        return dump_into_stdout(reader, topic, format, query);
    }
    // recordings would be lost by a mistake, also through a link
    if is_bag(&path) || path.canonicalize().is_ok_and(|target| is_bag(&target)) {
        bail!("cannot write messages into a bag file: {}", path.display());
    }

    let count = export_topic(reader, topic, format, &path, query)?;
    let messages = if count == 1 { "message" } else { "messages" };
    report(format_args!(
        "Dumped {count} {messages} into {}",
        path.display()
    ));
    Ok(())
}

fn is_bag(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["mcap", "db3"]
            .iter()
            .any(|it| extension.eq_ignore_ascii_case(it))
    })
}

fn dump_into_stdout(
    reader: &dyn BagReader,
    topic: &str,
    format: ExportFormat,
    query: &Query,
) -> RosPeekResult<()> {
    let mut is_closed = false;
    let mut out = BufWriter::new(Stdout {
        inner: io::stdout().lock(),
        is_closed: &mut is_closed,
    });
    let mut result = write_topic(reader, topic, format, &mut out, query).map(|_| ());
    if result.is_ok() && format == ExportFormat::Json {
        result = writeln!(out).and_then(|()| out.flush()).map_err(Into::into);
    }
    drop(out);
    // finish quietly if the reader such as `head` closes it
    if is_closed { Ok(()) } else { result }
}

/// Stdout that remembers whether it was closed, which is unknown from errors of JSON and CSV.
struct Stdout<'a> {
    inner: io::StdoutLock<'a>,
    is_closed: &'a mut bool,
}

impl Stdout<'_> {
    fn check<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        *self.is_closed |= matches!(&result, Err(e) if e.kind() == ErrorKind::BrokenPipe);
        result
    }
}

impl Write for Stdout<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let result = self.inner.write(data);
        self.check(result)
    }

    fn flush(&mut self) -> io::Result<()> {
        let result = self.inner.flush();
        self.check(result)
    }
}
