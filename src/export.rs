// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    io::{self, Write},
    path::Path,
};

pub struct Part {
    pub filename: String,
    pub chunks: Vec<String>,
}

pub fn render(parts: &[Part]) -> String {
    let mut out = String::from("# Meeting transcript\n");
    for (i, part) in parts.iter().enumerate() {
        if parts.len() > 1 {
            let mut name = String::new();
            for ch in part.filename.chars() {
                if ch.is_ascii_punctuation() {
                    name.push('\\');
                }
                name.push(if ch.is_control() { ' ' } else { ch });
            }
            out.push_str(&format!("\n## Part {} — {}\n", i + 1, name));
        }
        let mut has_text = false;
        for chunk in part
            .chunks
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            has_text = true;
            out.push('\n');
            out.push_str(chunk);
            out.push('\n');
        }
        if !has_text {
            out.push_str("\n_No speech returned._\n");
        }
    }
    out
}

pub fn save(path: &Path, text: &str, overwrite: bool) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(text.as_bytes())?;
    staged.as_file().sync_all()?;
    if overwrite {
        staged.persist(path).map_err(|e| e.error)?;
    } else {
        staged.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_preserves_order_unicode_and_no_speech_status() {
        let parts = [
            Part {
                filename: "二.mp3".into(),
                chunks: vec![" café ".into(), " ".into(), "第二段".into()],
            },
            Part {
                filename: "one.mp3".into(),
                chunks: vec![String::new()],
            },
        ];
        assert_eq!(
            render(&parts),
            "# Meeting transcript\n\n## Part 1 — 二\\.mp3\n\ncafé\n\n第二段\n\n## Part 2 — one\\.mp3\n\n_No speech returned._\n"
        );
    }

    #[test]
    fn save_needs_overwrite_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("会议.md");
        save(&path, "original", false).unwrap();
        assert_eq!(
            save(&path, "accidental overwrite", false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        save(&path, "écrit", true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "écrit");
    }
}
