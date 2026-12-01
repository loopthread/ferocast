use crate::models::FileInfo;

#[derive(Debug, Clone)]
pub struct SubTrack {
    pub index: usize,
    pub name: String,
    pub lang: String,
    pub format: String,
}

pub fn is_video(path: &str) -> bool {
    let lower = path.to_lowercase();
    [".mkv", ".mp4", ".avi", ".m4v", ".ts", ".mov", ".webm"]
        .iter()
        .any(|e| lower.ends_with(e))
}

pub fn is_sub(path: &str) -> bool {
    let lower = path.to_lowercase();
    [".srt", ".ass", ".ssa", ".vtt"]
        .iter()
        .any(|e| lower.ends_with(e))
}

fn ext(path: &str) -> String {
    path.rsplit('.').next().unwrap_or("").to_lowercase()
}

fn dir(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(d, _)| d.to_string())
        .unwrap_or_default()
}

fn stem(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| name.to_string())
}

fn episode_number(name: &str) -> Option<i32> {
    let lower = name.to_lowercase();

    // SxxEyy (also handles "S01 E02" loosely via the scan below)
    {
        let bytes = lower.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b's' {
                let rest = &lower[i + 1..];
                let season: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !season.is_empty() {
                    let after = &rest[season.len()..];
                    if let Some(rest2) = after.strip_prefix('e') {
                        let ep: String = rest2.chars().take_while(|c| c.is_ascii_digit()).collect();
                        if !ep.is_empty() {
                            return ep.parse().ok();
                        }
                    }
                }
            }
            i += 1;
        }
    }

    // 1x02 style
    {
        let bytes = lower.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'x'
                && i > 0
                && i + 1 < bytes.len()
                && bytes[i - 1].is_ascii_digit()
                && bytes[i + 1].is_ascii_digit()
            {
                let ep: String = lower[i + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if !ep.is_empty() {
                    return ep.parse().ok();
                }
            }
            i += 1;
        }
    }

    // "episode N" / "ep N" / "epN"
    if let Some(pos) = lower.find("episode") {
        let after = &lower[pos + "episode".len()..];
        let ep: String = after
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if !ep.is_empty() {
            return ep.parse().ok();
        }
    }
    {
        let bytes = lower.as_bytes();
        let mut i = 0;
        while i + 2 <= bytes.len() {
            if lower.get(i..i + 2) == Some("ep")
                && i + 2 < bytes.len()
                && bytes[i + 2].is_ascii_digit()
            {
                let ep: String = lower[i + 2..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if !ep.is_empty() {
                    return ep.parse().ok();
                }
            }
            i += 1;
        }
    }

    // standalone last number (1-3 digits)
    let mut last = None;
    for token in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.len() <= 3 && token.chars().all(|c| c.is_ascii_digit()) && !token.is_empty() {
            last = token.parse().ok();
        }
    }
    last
}

pub fn find_tracks(files: &[FileInfo], video_id: usize) -> Vec<SubTrack> {
    let videos: Vec<&FileInfo> = files.iter().filter(|f| is_video(&f.path)).collect();
    let video = match files.iter().find(|f| f.id == video_id) {
        Some(v) if is_video(&v.path) => v,
        _ => return vec![],
    };
    if !is_video(&video.path) {
        return vec![];
    }
    let single_video = videos.len() <= 1;

    let mut subs: Vec<&FileInfo> = files.iter().filter(|f| is_sub(&f.path)).collect();

    // directory containment filter
    let vdir = dir(&video.path);
    subs.retain(|s| {
        let sdir = dir(&s.path);
        if vdir.is_empty() || sdir.is_empty() {
            return true; // root matches
        }
        sdir == vdir
            || sdir.starts_with(&format!("{}/", vdir))
            || vdir.starts_with(&format!("{}/", sdir))
    });

    // if multiple videos, filter by name/episode
    if !single_video {
        let vstem = stem(&video.path);
        let vep = episode_number(&video.path);
        subs.retain(|s| {
            let sname = stem(&s.path);
            if sname.to_lowercase().starts_with(&vstem.to_lowercase())
                && let Some(rest) = sname.get(vstem.len()..)
            {
                let next = rest.chars().next();
                if next.map(|c| !c.is_alphanumeric()).unwrap_or(true) {
                    return true;
                }
            }
            if let (Some(a), Some(b)) = (vep, episode_number(&s.path))
                && a == b
            {
                return true;
            }
            false
        });
    }

    subs.into_iter()
        .map(|f| {
            let lang = detect_lang(&f.path);
            SubTrack {
                index: f.id,
                name: f.path.rsplit('/').next().unwrap_or(&f.path).to_string(),
                lang,
                format: ext(&f.path),
            }
        })
        .collect()
}

fn detect_lang(path: &str) -> String {
    let lower = path.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    for w in &words {
        match *w {
            "ru" | "rus" | "russian" => {
                return "ru".into();
            }
            "en" | "eng" | "english" => {
                return "en".into();
            }
            "ja" | "jpn" | "jap" | "japanese" => {
                return "ja".into();
            }
            _ => {}
        }
    }
    "und".into()
}

pub fn decode_bytes(bytes: &[u8]) -> String {
    decode_bytes_with(bytes, None)
}

/// Decode subtitle bytes using an optional encoding hint (e.g. "utf-8",
/// "windows-1251", "shift_jis", "euc-kr"). Falls back to BOM/UTF-8 detection
/// and then a best-effort chain of common legacy encodings.
pub fn decode_bytes_with(bytes: &[u8], encoding: Option<&str>) -> String {
    // BOM handling
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        && let Ok(s) = std::str::from_utf8(&bytes[3..])
    {
        return s.to_string();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        return cow.into_owned();
    }

    if let Some(label) = encoding
        && let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes())
    {
        let (cow, _, _) = enc.decode(bytes);
        return cow.trim_start_matches('\u{feff}').to_owned();
    }

    // UTF-8
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.trim_start_matches('\u{feff}').to_string();
    }

    // Auto-detect fallback chain for common legacy encodings.
    for label in [
        "windows-1251",
        "shift_jis",
        "euc-kr",
        "gb18030",
        "windows-1252",
    ] {
        if let Some(enc) = encoding_rs::Encoding::for_label(label.as_bytes()) {
            let (cow, _, had_errors) = enc.decode(bytes);
            if !had_errors {
                return cow.into_owned();
            }
        }
    }

    // Last resort: windows-1251 (never fails, may produce replacement chars).
    let (cow, _, _) = encoding_rs::WINDOWS_1251.decode(bytes);
    cow.into_owned()
}

pub fn srt_to_vtt(s: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for line in s.lines() {
        let t = line.trim();
        if t.is_empty() {
            out.push('\n');
            continue;
        }
        // timestamp line: 00:00:01,000 --> 00:00:02,000
        if t.contains("-->") {
            out.push_str(&t.replace(',', "."));
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

pub fn ass_to_vtt(s: &str) -> String {
    // parse Dialogue lines
    let mut events = Vec::new();
    let mut format_fields: Vec<String> = vec![];
    for line in s.lines() {
        let t = line.trim();
        if t.to_lowercase().starts_with("format:") {
            format_fields = t[7..].split(',').map(|x| x.trim().to_lowercase()).collect();
            continue;
        }
        if t.to_lowercase().starts_with("dialogue:") {
            let rest = &t[9..];
            // split into fields by comma, but text may contain commas; format count determines
            let parts: Vec<&str> = rest.splitn(format_fields.len(), ',').collect();
            if parts.len() < format_fields.len() {
                continue;
            }
            let mut start = String::new();
            let mut end = String::new();
            let mut text = String::new();
            for (i, f) in format_fields.iter().enumerate() {
                match f.as_str() {
                    "start" => start = parts[i].trim().to_string(),
                    "end" => end = parts[i].trim().to_string(),
                    "text" => text = parts[i].trim().to_string(),
                    _ => {}
                }
            }
            // convert ass time h:mm:ss.cc to vtt hh:mm:ss.mmm? keep as is-ish
            let start = ass_time_to_vtt(&start);
            let end = ass_time_to_vtt(&end);
            let text = text
                .replace("\\N", "\n")
                .replace("\\n", "\n")
                .replace("\\h", " ");
            // remove override blocks
            let text = remove_braces(&text);
            if start.is_empty() || end.is_empty() {
                continue;
            }
            events.push((start, end, text));
        }
    }
    events.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::from("WEBVTT\n\n");
    for (s, e, t) in events {
        out.push_str(&format!("{} --> {}\n{}\n\n", s, e, t));
    }
    out
}

fn remove_braces(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            if depth > 0 {
                depth -= 1;
            }
        } else if depth == 0 {
            out.push(c);
        }
    }
    out
}

fn ass_time_to_vtt(t: &str) -> String {
    // h:mm:ss.cc -> hh:mm:ss.mmm (approx, cs to ms *10)
    let parts: Vec<&str> = t.split(':').collect();
    if parts.len() != 3 {
        return t.to_string();
    }
    let h = parts[0];
    let m = parts[1];
    let sec = parts[2];
    if let Some((s, cs)) = sec.split_once('.') {
        // ASS centiseconds -> VTT milliseconds (multiply by 10).
        let cs_num: u32 = cs.trim().parse().unwrap_or(0);
        let ms = format!("{:03}", cs_num.saturating_mul(10));
        let ms = &ms[..3.min(ms.len())];
        return format!("{:0>2}:{:0>2}:{}.{}", h, m, s, ms);
    }
    format!("{}:{}:{}", h, m, sec)
}

pub fn vtt_passthrough(s: &str) -> String {
    if s.trim_start().starts_with("WEBVTT") {
        s.to_string()
    } else {
        format!("WEBVTT\n\n{}", s)
    }
}

pub fn convert(path: &str, content: &str) -> String {
    let lower = path.to_lowercase();
    if lower.ends_with(".srt") {
        srt_to_vtt(content)
    } else if lower.ends_with(".ass") || lower.ends_with(".ssa") {
        ass_to_vtt(content)
    } else if lower.ends_with(".vtt") {
        vtt_passthrough(content)
    } else {
        content.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srt_converts() {
        let v = srt_to_vtt("1\n00:00:01,000 --> 00:00:02,000\nhi\n");
        assert!(v.contains("WEBVTT"));
        assert!(v.contains("00:00:01.000 --> 00:00:02.000"));
    }
    #[test]
    fn episode_number_handles_multibyte_names() {
        assert_eq!(episode_number("中文 07.mkv"), Some(7));
        assert_eq!(episode_number("show €ep3.mkv"), Some(3));
    }
    #[test]
    fn find_tracks_handles_multibyte_video_stems() {
        let files = vec![
            FileInfo {
                id: 1,
                path: "İ1.mkv".into(),
                length: 1,
                downloaded: 0,
            },
            FileInfo {
                id: 2,
                path: "İ2.mkv".into(),
                length: 1,
                downloaded: 0,
            },
            FileInfo {
                id: 3,
                path: "i\u{307}1x.srt".into(),
                length: 1,
                downloaded: 0,
            },
        ];
        let _ = find_tracks(&files, 1);
    }
    #[test]
    fn detect_lang_works() {
        assert_eq!(detect_lang("movie.rus.srt"), "ru");
        assert_eq!(detect_lang("movie.eng.srt"), "en");
    }
}
