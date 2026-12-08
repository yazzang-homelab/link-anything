use crate::ProtocolError;

/// Converts an SRT subtitle file into WebVTT format.
pub fn srt_to_vtt(input: &str) -> String {
    let cleaned = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut out = String::from("WEBVTT\n\n");

    for block in cleaned.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        if lines.is_empty() {
            continue;
        }
        let mut idx = 0;
        if lines[0].trim().chars().all(|c| c.is_ascii_digit()) && lines.len() > 1 {
            idx = 1;
        }
        if idx >= lines.len() {
            continue;
        }
        let time_line = lines[idx];
        if !time_line.contains("-->") {
            continue;
        }
        out.push_str(&convert_srt_timestamp_line(time_line));
        out.push('\n');
        for line in &lines[idx + 1..] {
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    }

    out
}

fn convert_srt_timestamp_line(line: &str) -> String {
    let mut parts = line.splitn(2, "-->");
    let start = parts.next().unwrap_or("").trim().replace(',', ".");
    let rest = parts.next().unwrap_or("").trim();
    // Preserve optional cue settings after the end timestamp while fixing the comma in the end timestamp.
    let mut rest_tokens = rest.splitn(2, char::is_whitespace);
    let end = rest_tokens.next().unwrap_or("").replace(',', ".");
    if let Some(settings) = rest_tokens.next() {
        format!("{start} --> {end} {settings}")
    } else {
        format!("{start} --> {end}")
    }
}

/// Converts an ASS/SSA subtitle file into WebVTT format.
pub fn ass_to_vtt(input: &str) -> String {
    let cleaned = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut out = String::from("WEBVTT\n\n");

    let mut in_events = false;
    let mut start_idx = 1usize;
    let mut end_idx = 2usize;
    let mut text_idx = 9usize;
    let mut field_count = 10usize;

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_events = line.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(fmt) = line.strip_prefix("Format:") {
            let cols: Vec<String> = fmt
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .collect();
            field_count = cols.len().max(1);
            for (i, col) in cols.iter().enumerate() {
                match col.as_str() {
                    "start" => start_idx = i,
                    "end" => end_idx = i,
                    "text" => text_idx = i,
                    _ => {}
                }
            }
            continue;
        }
        if let Some(payload) = line.strip_prefix("Dialogue:") {
            let fields: Vec<&str> = payload.splitn(field_count, ',').collect();
            if fields.len() <= start_idx.max(end_idx).max(text_idx) {
                continue;
            }
            let Some(start) = ass_time_to_vtt(fields[start_idx].trim()) else {
                continue;
            };
            let Some(end) = ass_time_to_vtt(fields[end_idx].trim()) else {
                continue;
            };
            let text = clean_ass_text(fields[text_idx]);
            if text.is_empty() {
                continue;
            }
            out.push_str(&format!("{start} --> {end}\n{text}\n\n"));
        }
    }

    out
}

fn ass_time_to_vtt(raw: &str) -> Option<String> {
    let (hms, cs_str) = raw.split_once('.')?;
    let mut parts = hms.split(':');
    let h: u32 = parts.next()?.trim().parse().ok()?;
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let s: u32 = parts.next()?.trim().parse().ok()?;
    let cs: u32 = cs_str
        .trim()
        .chars()
        .take(2)
        .collect::<String>()
        .parse()
        .ok()?;
    let ms = cs * 10;
    Some(format!("{h:02}:{m:02}:{s:02}.{ms:03}"))
}

fn clean_ass_text(raw: &str) -> String {
    let mut stripped = String::with_capacity(raw.len());
    let mut in_brace = false;
    for ch in raw.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            _ if !in_brace => stripped.push(ch),
            _ => {}
        }
    }
    stripped
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
        .trim()
        .to_string()
}

/// Converts `.vtt`, `.srt`, `.ass`, or `.ssa` subtitle contents into WebVTT.
pub fn convert_subtitle_to_vtt(ext: &str, content: &str) -> Result<String, ProtocolError> {
    match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "vtt" => Ok(content.trim_start_matches('\u{feff}').to_string()),
        "srt" => Ok(srt_to_vtt(content)),
        "ass" | "ssa" => Ok(ass_to_vtt(content)),
        other => Err(ProtocolError::UnsupportedSubtitleFormat(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_srt_with_bom_and_commas() {
        let srt = "\u{feff}1\r\n00:00:01,250 --> 00:00:04,500\r\nHello world\r\nSecond line\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,100 align:start\r\nAnother line\r\n";
        let vtt = srt_to_vtt(srt);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.250 --> 00:00:04.500\nHello world\nSecond line"));
        assert!(vtt.contains("00:01:00.000 --> 00:01:02.100 align:start\nAnother line"));
    }

    #[test]
    fn converts_ass_dialogue_and_strips_tags() {
        let ass = "[Script Info]\nTitle: Demo\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:05.12,0:00:08.50,Default,,0,0,0,,{\\i1}First\\NSecond{\\i0}\n";
        let vtt = ass_to_vtt(ass);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:05.120 --> 00:00:08.500\nFirst\nSecond"));
    }

    #[test]
    fn rejects_unknown_subtitle_format() {
        assert!(convert_subtitle_to_vtt("sub", "raw").is_err());
    }
}
