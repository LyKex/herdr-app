//! Fetch bytes through the same machine.exec transport as Files. The app
//! caps the base64 JSON reply at 8 MiB, so leave room for encoding and stderr.
use crate::mods::run_remote;

const CHUNK: usize = 4 * 1024 * 1024;
const LIMIT: usize = 64 * 1024 * 1024;
const BLOCK: usize = 65536;
const TOO_LARGE: &str = "Remote PDFs are limited to 64 MiB.";
const CHANGED: &str = "The remote PDF changed during transfer. Reopen it to try again.";

// The path is a separate argv entry. GNU and BSD stat differ. Check the
// identity, length and timestamps before and after each bounded read.
const READ_UNIX: &str = r#"
test -f "$1" || exit 41
stamp() {
    stat -Lc '%s:%i:%y:%z' "$1" 2>/dev/null || stat -Lf '%z:%i:%m:%c' "$1"
}
before=$(stamp "$1") || exit 44
[ "${before%%:*}" -le "$5" ] || exit 42
printf '%s\n' "$before"
dd if="$1" bs="$2" skip="$3" count="$4" || exit 45
after=$(stamp "$1") || exit 43
[ "$before" = "$after" ] || exit 43
"#;

/// A remote path belongs to the server's filesystem, even on a Windows client.
pub(super) fn parts(path: &str) -> Option<(&str, &str)> {
    if path.contains('\0') {
        return None;
    }
    let split = if path.starts_with('/') {
        path.rfind('/')?
    } else {
        let native = path.replace('/', "\\");
        let drive = matches!(
            native.as_bytes(),
            [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]
        );
        if !(drive || native.starts_with(r"\\"))
            || !crate::mods::windows_preview_path_allowed(&native)
        {
            return None;
        }
        path.rfind(['/', '\\'])?
    };
    let name = &path[split + 1..];
    let root = split == 0 || (split == 2 && !path.starts_with('/') && path.as_bytes()[1] == b':');
    (!name.is_empty()).then_some((&path[..split + usize::from(root)], name))
}

fn chunk(machine: &str, path: &str, offset: usize) -> Result<Vec<u8>, String> {
    let (code, out, _) = if path.starts_with('/') {
        let args = [
            "-c".into(),
            READ_UNIX.into(),
            "pdf".into(),
            path.into(),
            BLOCK.to_string(),
            (offset / BLOCK).to_string(),
            (CHUNK / BLOCK).to_string(),
            LIMIT.to_string(),
        ];
        run_remote(machine, "sh", &args, None)?
    } else {
        let path = crate::programs::powershell_quote(&path.replace('/', "\\"));
        let script = format!(
            r#"
            $ErrorActionPreference = 'Stop'
            $file = Get-Item -LiteralPath {path} -Force -ErrorAction SilentlyContinue
            if ($file -isnot [IO.FileInfo]) {{ exit 41 }}
            $stream = $file.OpenRead()
            try {{
                if ($stream.Length -gt {LIMIT}) {{ exit 42 }}
                $stamp = "$($stream.Length):$($file.LastWriteTimeUtc.Ticks)`n"
                $header = [Text.Encoding]::ASCII.GetBytes($stamp)
                $stream.Position = {offset}
                $bytes = [IO.BinaryReader]::new($stream).ReadBytes({CHUNK})
                $out = [Console]::OpenStandardOutput()
                $out.Write($header, 0, $header.Length)
                $out.Write($bytes, 0, $bytes.Length)
            }} finally {{ $stream.Dispose() }}
        "#
        );
        run_remote(
            machine,
            "powershell.exe",
            &[
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                script,
            ],
            None,
        )?
    };
    match code {
        0 => Ok(out),
        41 => Err("The remote path is missing or is not a regular file.".into()),
        42 => Err(TOO_LARGE.into()),
        43 => Err(CHANGED.into()),
        44 => Err("Could not stat the remote PDF.".into()),
        _ => Err(format!("Could not read the remote PDF (exit code {code}).")),
    }
}

pub(super) fn read(
    machine: &str,
    path: &str,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<u8>, String> {
    collect(|offset| {
        if cancelled() {
            return Err("PDF preview closed.".into());
        }
        chunk(machine, path, offset)
    })
}

fn collect(mut fetch: impl FnMut(usize) -> Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut stamp = None;
    loop {
        let reply = fetch(bytes.len())?;
        let end = reply
            .iter()
            .take(256)
            .position(|&b| b == b'\n')
            .ok_or("Missing remote PDF metadata.")?;
        let header =
            std::str::from_utf8(&reply[..end]).map_err(|_| "Invalid remote PDF metadata.")?;
        let size = header
            .split_once(':')
            .and_then(|(n, _)| n.parse::<usize>().ok())
            .ok_or("Invalid remote PDF size.")?;
        if size > LIMIT {
            return Err(TOO_LARGE.into());
        }
        if stamp.get_or_insert_with(|| header.to_owned()) != header {
            return Err(CHANGED.into());
        }
        let data = &reply[end + 1..];
        if data.len() != (size - bytes.len()).min(CHUNK) {
            return Err("Incomplete remote PDF read.".into());
        }
        bytes.extend_from_slice(data);
        if bytes.len() == size {
            return Ok(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_paths_do_not_depend_on_client_os() {
        assert_eq!(parts("/a.pdf"), Some(("/", "a.pdf")));
        assert_eq!(parts(r"/文档/a\b.pdf"), Some(("/文档", r"a\b.pdf")));
        assert_eq!(parts("C:/draft.pdf"), Some(("C:/", "draft.pdf")));
        assert_eq!(
            parts(r"D:\Home\docs/a.pdf"),
            Some((r"D:\Home\docs", "a.pdf"))
        );
        assert_eq!(
            parts(r"\\server\papers\a.pdf"),
            Some((r"\\server\papers", "a.pdf"))
        );
        for invalid in [
            "relative.pdf",
            "C:relative.pdf",
            "/dir/",
            "/a\0b",
            r"\\.\pipe\test",
            r"\\host\IPC$\file",
        ] {
            assert!(parts(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn reads_binary_in_bounded_chunks_and_stops_at_exact_size() {
        for size in [CHUNK, CHUNK + 3] {
            let mut offsets = vec![];
            let bytes = collect(|offset| {
                offsets.push(offset);
                let mut reply = format!("{size}:same\n").into_bytes();
                reply.extend(vec![
                    if offset == 0 { 0xff } else { 0 };
                    (size - offset).min(CHUNK)
                ]);
                Ok(reply)
            })
            .unwrap();
            assert_eq!(bytes.len(), size);
            assert!(bytes[..CHUNK].iter().all(|&b| b == 0xff));
            assert_eq!(&bytes[CHUNK..], &vec![0; size - CHUNK]);
            assert_eq!(
                offsets,
                if size == CHUNK {
                    vec![0]
                } else {
                    vec![0, CHUNK]
                }
            );
        }
    }

    #[test]
    fn rejects_invalid_or_inconsistent_transfers() {
        for invalid in [
            b"no header".as_slice(),
            b"x:stamp\n",
            b"2:stamp\na",
            b"1:stamp\nab",
        ] {
            assert!(collect(|_| Ok(invalid.to_vec())).is_err());
        }
        assert_eq!(
            collect(|_| Ok(format!("{}:oversize\n", LIMIT + 1).into_bytes())).unwrap_err(),
            TOO_LARGE
        );
        let err = collect(|offset| {
            let mut reply = format!("{}:{offset}\n", CHUNK + 1).into_bytes();
            if offset == 0 {
                reply.extend(vec![0; CHUNK]);
            }
            Ok(reply)
        })
        .unwrap_err();
        assert_eq!(err, CHANGED);
        assert_eq!(collect(|_| Err("offline".into())).unwrap_err(), "offline");
    }

    #[cfg(unix)]
    #[test]
    fn shell_reads_literal_paths_and_rejects_oversize_and_non_files() {
        let dir = crate::test_tmp().join(format!("herdr-pdf-read-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("draft ' $USER 中文.pdf");
        let run = |path: &std::path::Path, offset: usize| {
            std::process::Command::new("sh")
                .args(["-c", READ_UNIX, "pdf"])
                .arg(path)
                .args([
                    BLOCK.to_string(),
                    (offset / BLOCK).to_string(),
                    (CHUNK / BLOCK).to_string(),
                    LIMIT.to_string(),
                ])
                .output()
                .unwrap()
        };
        let mut expected = vec![0xff; CHUNK];
        expected.extend_from_slice(b"\0\n\xff");
        std::fs::write(&path, &expected).unwrap();
        let result = collect(|offset| {
            let out = run(&path, offset);
            assert!(out.status.success(), "{:?}", out.stderr);
            Ok(out.stdout)
        })
        .unwrap();
        assert_eq!(result.len(), expected.len());
        assert!(result == expected);
        std::fs::File::create(&path)
            .unwrap()
            .set_len(LIMIT as u64 + 1)
            .unwrap();
        let large = run(&path, 0);
        assert_eq!(large.status.code(), Some(42));
        assert!(large.stdout.is_empty());
        assert_eq!(run(&dir, 0).status.code(), Some(41));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
