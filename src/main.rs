use clap::Parser;
use std::fmt::Write as _; // write! on String; the alias avoids clashing with io::Write
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::process::ExitCode;

const DEFAULT_COLUMNS: usize = 16;
const MAX_COLUMNS: usize = 256;

#[derive(Parser, Debug)]
#[command(version, about = "Dump a file in hexadecimal and ASCII")]
struct Args {
    /// Bytes (columns) per line
    #[arg(short = 'c', long, default_value_t = DEFAULT_COLUMNS)]
    columns: usize,

    /// Print at most this many bytes
    #[arg(short = 'n', long)]
    limit: Option<u64>,

    /// Files to dump ('-' for stdin; omit to read stdin)
    #[arg(value_name = "FILE")]
    paths: Vec<String>,
}

#[derive(Clone, Copy)]
struct Options {
    columns: usize,
    limit: Option<u64>,
}

/// Keep `-c` inside a sane range so the byte buffer cannot explode.
fn valid_columns(columns: usize) -> bool {
    (1..=MAX_COLUMNS).contains(&columns)
}

/// Format a block of bytes as one complete hexdump line.
/// The width and the middle gap are computed from the column count.
fn format_line(offset: usize, chunk: &[u8], columns: usize) -> String {
    let has_gap = columns.is_multiple_of(2);
    let hex_width = columns
        .saturating_mul(3)
        .saturating_add(usize::from(has_gap));
    let middle = columns / 2;

    let mut hex = String::with_capacity(hex_width);
    for (index, &byte) in chunk.iter().enumerate() {
        if has_gap && index == middle {
            hex.push(' ');
        }
        write!(hex, "{byte:02x} ").expect("writing to a String cannot fail");
    }

    let ascii: String = chunk
        .iter()
        .map(|&byte| {
            if (0x20..=0x7e).contains(&byte) {
                byte as char
            } else {
                '.'
            }
        })
        .collect();

    format!("{offset:08x}  {hex:<hex_width$} |{ascii}|")
}

/// Fill `buffer` until it is full or the input reaches EOF.
/// Returns (bytes_read, reached_eof).
fn read_block<R: Read>(input: &mut R, buffer: &mut [u8]) -> io::Result<(usize, bool)> {
    let mut filled = 0;
    while filled < buffer.len() {
        match input.read(&mut buffer[filled..]) {
            Ok(0) => return Ok((filled, true)),
            Ok(count) => filled += count,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok((filled, false))
}

/// Dump any input to any output: it knows nothing about files or the screen.
/// `limit` uses `take`: once exhausted, `read` returns 0 just like EOF.
fn dump<R: Read, W: Write>(input: R, output: &mut W, options: Options) -> io::Result<()> {
    let mut input = input.take(options.limit.unwrap_or(u64::MAX));
    let mut buffer = vec![0u8; options.columns];
    let mut total = 0usize;

    loop {
        let (bytes_read, eof) = read_block(&mut input, &mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        writeln!(
            output,
            "{}",
            format_line(total, &buffer[..bytes_read], options.columns)
        )?;
        total += bytes_read;
        if eof {
            break;
        }
    }

    if total > 0 {
        writeln!(output, "{total:08x}")?;
    }
    output.flush()?;
    Ok(())
}

fn is_broken_pipe(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::BrokenPipe
}

/// Prepare one destination (header, open, dump) using `?` throughout.
fn process_path<W: Write>(
    path: &str,
    output: &mut W,
    multiple: bool,
    options: Options,
) -> io::Result<()> {
    if multiple {
        writeln!(output, "==> {path} <==")?;
    }

    if path == "-" {
        dump(io::stdin().lock(), output, options)
    } else {
        dump(BufReader::new(File::open(path)?), output, options)
    }
}

fn main() -> ExitCode {
    let args = Args::parse();

    if !valid_columns(args.columns) {
        eprintln!("-c must be between 1 and {MAX_COLUMNS}");
        return ExitCode::FAILURE;
    }

    let options = Options {
        columns: args.columns,
        limit: args.limit,
    };
    let multiple = args.paths.len() > 1;
    let paths = if args.paths.is_empty() {
        vec!["-".to_string()] // no files: read stdin
    } else {
        args.paths
    };

    let stdout = io::stdout();
    let mut output = stdout.lock();
    let mut had_error = false;

    for path in &paths {
        match process_path(path, &mut output, multiple, options) {
            Ok(()) => {}
            Err(e) if is_broken_pipe(&e) => return ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Cannot process '{path}': {e}");
                had_error = true; // keep going with the remaining files
            }
        }
    }

    if had_error {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_COLUMNS, MAX_COLUMNS, Options, dump, format_line, valid_columns};
    use std::io::{self, Read, Write};

    fn options() -> Options {
        Options {
            columns: 16,
            limit: None,
        }
    }

    /// Simulates a Read that returns at most 1 byte per call.
    struct SlowReader<'a> {
        data: &'a [u8],
    }

    impl Read for SlowReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let count = buf.len().min(self.data.len()).min(1);
            buf[..count].copy_from_slice(&self.data[..count]);
            self.data = &self.data[count..];
            Ok(count)
        }
    }

    /// Simulates a closed pipe: write! must return Err, not panic.
    struct BrokenPipeWriter;

    impl Write for BrokenPipeWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "broken pipe"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn formats_hello_rust_line() {
        assert_eq!(
            format_line(0, b"Hello Rust!\n", 16),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|"
        );
    }

    #[test]
    fn formats_full_line_with_center_gap() {
        assert_eq!(
            format_line(0, b"ABCDEFGHIJKLMNOP", 16),
            "00000000  41 42 43 44 45 46 47 48  49 4a 4b 4c 4d 4e 4f 50  |ABCDEFGHIJKLMNOP|"
        );
    }

    #[test]
    fn short_line_keeps_bar_aligned() {
        assert_eq!(
            format_line(0x20, &[0x36, 0x37, 0x38, 0x39, 0x00, 0x01, 0x7f], 16),
            "00000020  36 37 38 39 00 01 7f                              |6789...|"
        );
    }

    #[test]
    fn offset_always_has_eight_digits() {
        assert!(format_line(0x10, b"QRSTUVWXYZ012345", 16).starts_with("00000010  "));
    }

    #[test]
    fn rejects_invalid_column_counts() {
        assert!(!valid_columns(0));
        assert!(valid_columns(1));
        assert!(valid_columns(DEFAULT_COLUMNS));
        assert!(valid_columns(MAX_COLUMNS));
        assert!(!valid_columns(MAX_COLUMNS + 1));
        assert!(!valid_columns(usize::MAX));
    }

    #[test]
    fn ascii_boundaries() {
        let line = format_line(0, &[0x1f, 0x20, 0x7e, 0x7f, 0x80, 0xff], 16);
        assert!(line.starts_with("00000000  1f 20 7e 7f 80 ff"));
        assert!(line.ends_with("|. ~...|"));
    }

    #[test]
    fn center_gap_at_eight_and_nine_bytes() {
        let eight = format_line(0, b"ABCDEFGH", 16);
        let nine = format_line(0, b"ABCDEFGHI", 16);
        assert!(eight.starts_with("00000000  41 42 43 44 45 46 47 48 "));
        assert!(nine.starts_with("00000000  41 42 43 44 45 46 47 48  49 "));
    }

    #[test]
    fn empty_chunk() {
        let line = format_line(0, &[], 16);
        assert!(line.starts_with("00000000  "));
        assert!(line.ends_with("||"));
        assert_eq!(line.len(), 8 + 2 + 49 + 1 + 2);
    }

    #[test]
    fn eight_columns_with_center_gap() {
        assert_eq!(
            format_line(0, b"ABCDEFGH", 8),
            "00000000  41 42 43 44  45 46 47 48  |ABCDEFGH|"
        );
    }

    #[test]
    fn odd_columns_have_no_center_gap() {
        assert_eq!(format_line(0, b"abc", 3), "00000000  61 62 63  |abc|");
    }

    #[test]
    fn dumps_memory_to_memory() {
        let mut output = Vec::new();
        dump(&b"Hello Rust!\n"[..], &mut output, options()).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|\n0000000c\n"
        );
    }

    #[test]
    fn dumps_with_eight_columns() {
        let mut output = Vec::new();
        dump(
            &b"ABCDEFGHI"[..],
            &mut output,
            Options {
                columns: 8,
                limit: None,
            },
        )
        .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.starts_with("00000000  41 42 43 44  45 46 47 48  |ABCDEFGH|\n"));
        assert!(text.contains("00000008  49"));
        assert!(text.ends_with("|I|\n00000009\n"));
    }

    #[test]
    fn empty_input_prints_nothing() {
        let mut output = Vec::new();
        dump(&[][..], &mut output, options()).unwrap();
        assert!(output.is_empty());
    }

    #[test]
    fn limit_splits_line() {
        let mut output = Vec::new();
        dump(
            &b"Hello Rust!\nABCDE"[..],
            &mut output,
            Options {
                columns: 16,
                limit: Some(12),
            },
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "00000000  48 65 6c 6c 6f 20 52 75  73 74 21 0a              |Hello Rust!.|\n0000000c\n"
        );
    }

    #[test]
    fn zero_limit_prints_nothing() {
        let mut output = Vec::new();
        dump(
            &b"Hola"[..],
            &mut output,
            Options {
                columns: 16,
                limit: Some(0),
            },
        )
        .unwrap();
        assert!(output.is_empty());
    }

    #[test]
    fn partial_reads_do_not_create_short_lines() {
        let data = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let mut normal = Vec::new();
        dump(&data[..], &mut normal, options()).unwrap();

        let mut slow = Vec::new();
        dump(SlowReader { data: &data[..] }, &mut slow, options()).unwrap();

        assert_eq!(normal, slow); // identical output even when reading 1 byte at a time
        assert_eq!(slow.iter().filter(|&&byte| byte == b'\n').count(), 4); // 3 lines + total
    }

    #[test]
    fn broken_pipe_returns_error_instead_of_panic() {
        let error = dump(&b"Hola"[..], &mut BrokenPipeWriter, options()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
