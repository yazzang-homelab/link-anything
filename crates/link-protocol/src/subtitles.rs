use crate::ProtocolError;

/// Converts an SRT subtitle file into WebVTT format.
pub fn srt_to_vtt(input: &str) -> String {
    let cleaned = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut lines = cleaned.lines().peekable();
    let mut out = String::from("WEBVTT\n\n");

    while let Some(line) = lines.next() {
        let Some(timing) = srt_timing(line) else {
            continue;
        };
        let mut text = Vec::new();
        while let Some(line) = lines.next_if(|l| srt_timing(l).is_none()) {
            text.push(line.trim_end());
        }
        // The number of the next cue stands right above its timing.
        if lines.peek().is_some()
            && text
                .last()
                .is_some_and(|l| !l.is_empty() && l.trim().bytes().all(|b| b.is_ascii_digit()))
        {
            text.pop();
        }
        // A blank line would end the cue in WebVTT.
        text.retain(|l| !l.trim().is_empty());
        if !text.is_empty() {
            out.push_str(&format!("{timing}\n{}\n\n", text.join("\n")));
        }
    }

    out
}

/// `00:00:01,250 --> 00:00:04,500 align:start` in WebVTT notation, or `None` for any other line.
fn srt_timing(line: &str) -> Option<String> {
    let (start, rest) = line.split_once("-->")?;
    let (end, settings) = rest
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((rest.trim(), ""));
    let (start, end) = (vtt_time(srt_time_ms(start)?), vtt_time(srt_time_ms(end)?));
    // Positions of other players (`X1:63 X2:223`) mean nothing to a browser.
    let settings: Vec<&str> = settings
        .split_whitespace()
        .filter(|s| !s.starts_with(['X', 'Y']))
        .collect();
    Some(
        format!("{start} --> {end} {}", settings.join(" "))
            .trim_end()
            .to_string(),
    )
}

/// Accepts what is found in real files: one-digit hours, `.` for `,`, missing or short fractions.
fn srt_time_ms(raw: &str) -> Option<u64> {
    let (clock, fraction) = raw
        .trim()
        .split_once([',', '.'])
        .unwrap_or((raw.trim(), ""));
    let mut seconds = 0u64;
    for part in clock.split(':') {
        seconds = seconds
            .checked_mul(60)?
            .checked_add(part.trim().parse().ok()?)?;
    }
    let fraction: String = fraction.chars().chain("000".chars()).take(3).collect();
    seconds
        .checked_mul(1000)?
        .checked_add(fraction.trim().parse().ok()?)
}

fn vtt_time(ms: u64) -> String {
    let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    format!("{h:02}:{m:02}:{s:02}.{:03}", ms % 1000)
}

/// Converts a SAMI (`.smi`) subtitle file, the usual format in Korea, into WebVTT format.
///
/// Files with several languages mark each paragraph with a class. The language of the first
/// paragraph with text is used.
pub fn smi_to_vtt(input: &str) -> String {
    const LAST_CUE_MS: u64 = 5000;
    // Same length as `input`, so positions found here are valid there.
    let lower = input.to_ascii_lowercase();
    let mut cues: Vec<(u64, String)> = Vec::new();
    let mut language: Option<&str> = None;

    let syncs: Vec<usize> = lower.match_indices("<sync").map(|(i, _)| i).collect();
    for (n, &at) in syncs.iter().enumerate() {
        let until = syncs.get(n + 1).copied().unwrap_or(lower.len());
        let Some(tag_end) = lower[at..until].find('>').map(|i| at + i + 1) else {
            continue;
        };
        let Some(start) = attribute(&lower[at..tag_end], "start").and_then(|v| v.parse().ok())
        else {
            continue;
        };
        let body = tag_end..until;
        let mut paragraphs: Vec<usize> = lower[body.clone()]
            .match_indices("<p")
            .map(|(i, _)| body.start + i)
            .filter(|i| lower[i + 2..].starts_with([' ', '>', '\t', '\r', '\n']))
            .collect();
        if paragraphs.is_empty() {
            paragraphs.push(body.start);
        }
        for (k, &from) in paragraphs.iter().enumerate() {
            let to = paragraphs.get(k + 1).copied().unwrap_or(body.end);
            let tag = lower[from..to]
                .starts_with("<p")
                .then(|| lower[from..to].split('>').next())
                .flatten();
            let class = tag.and_then(|t| attribute(t, "class"));
            let text = sami_text(&input[from..to]);
            if class.is_some() && !text.is_empty() {
                language = language.or(class);
            }
            if class.is_none() || language.is_none() || class == language {
                cues.push((start, text));
            }
        }
    }
    cues.sort_by_key(|(start, _)| *start);

    let mut out = String::from("WEBVTT\n\n");
    for (i, (start, text)) in cues.iter().enumerate() {
        if text.is_empty() {
            continue; // Only clears the screen.
        }
        let end = cues[i + 1..]
            .iter()
            .map(|(next, _)| *next)
            .find(|next| next > start)
            .unwrap_or(start + LAST_CUE_MS);
        out.push_str(&format!(
            "{} --> {}\n{text}\n\n",
            vtt_time(*start),
            vtt_time(end)
        ));
    }
    out
}

/// The value of `name=value` in a lower-case tag, with or without quotes.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = tag.split_once(name)?;
    let value = rest
        .trim_start()
        .strip_prefix('=')?
        .trim_start_matches([' ', '"', '\'']);
    let end = value
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '>' | '/'))
        .unwrap_or(value.len());
    Some(&value[..end]).filter(|v| !v.is_empty())
}

/// The text of a SAMI paragraph as WebVTT cue text.
fn sami_text(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = "";
            break;
        };
        let tag = &rest[open + 1..open + close];
        if tag.get(..2).is_some_and(|t| t.eq_ignore_ascii_case("br")) {
            text.push('\u{1}');
        }
        rest = &rest[open + close + 1..];
    }
    text.push_str(rest);

    let text = text.replace(['\r', '\n'], " ");
    text.split('\u{1}')
        .map(|line| {
            line.replace("&nbsp;", " ")
                .replace("&nbsp", " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        // "-->" may not appear in cue text.
        .replace("-->", "--&gt;")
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

/// Converts `.vtt`, `.srt`, `.smi`, `.ass`, or `.ssa` subtitle contents into WebVTT.
pub fn convert_subtitle_to_vtt(ext: &str, content: &str) -> Result<String, ProtocolError> {
    match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "vtt" => Ok(content.trim_start_matches('\u{feff}').to_string()),
        "srt" => Ok(srt_to_vtt(content)),
        "smi" => Ok(smi_to_vtt(content)),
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
    fn keeps_every_cue_of_an_untidy_srt() {
        let srt = "1\n0:00:01,5 --> 0:00:02\nOne\n\n\n2\n00:00:03.000 --> 00:00:04.000 X1:10 X2:20\nTwo\n \nstill two\n3\n00:01:00,000 --> 00:01:01,000\n1984\n";
        assert_eq!(
            srt_to_vtt(srt),
            "WEBVTT\n\n\
             00:00:01.500 --> 00:00:02.000\nOne\n\n\
             00:00:03.000 --> 00:00:04.000\nTwo\nstill two\n\n\
             00:01:00.000 --> 00:01:01.000\n1984\n\n"
        );
    }

    #[test]
    fn converts_smi_with_two_languages() {
        let smi = "<SAMI><HEAD><STYLE><!-- .KRCC {lang:ko-KR;} --></STYLE></HEAD><BODY>\r\n\
            <SYNC Start=1000><P Class=KRCC>\r\n안녕하세요<br>반갑습니다\r\n\
            <SYNC Start=1000><P Class=ENCC>Hello\r\n\
            <SYNC Start=\"3000\"><P Class=\"KRCC\">&nbsp;\r\n\
            <sync start=61500><p class=krcc><font color=\"#ff0000\">다음</font> --> 장면\r\n\
            <SYNC Start=62000><P Class=ENCC>Next\r\n</BODY></SAMI>";
        assert_eq!(
            convert_subtitle_to_vtt("SMI", smi).unwrap(),
            "WEBVTT\n\n\
             00:00:01.000 --> 00:00:03.000\n안녕하세요\n반갑습니다\n\n\
             00:01:01.500 --> 00:01:06.500\n다음 --&gt; 장면\n\n"
        );
    }

    #[test]
    fn damaged_smi_files_do_not_panic() {
        for smi in [
            "",
            "<SYNC",
            "<SYNC Start=>가",
            "<SYNC Start=99999999999999999999><P>가",
            "<SYNC Start=1><P Class=KRCC",
            "<SYNC Start=1><P><가나",
        ] {
            assert!(smi_to_vtt(smi).starts_with("WEBVTT"));
        }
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
