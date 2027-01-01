use crate::fast_path::normalize_stt_aliases;
use agent_providers::OcrLine;
use agent_types::{LogicalPoint, LogicalRect};
use agent_vision::{AtspiElement, MonitorGeometry, frame_to_logical};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiElement {
    pub id: usize,
    pub role: String,
    pub label: String,
    pub target: LogicalPoint,
    pub rect: LogicalRect,
}

#[must_use]
pub fn build_ui_elements(
    atspi: &[AtspiElement],
    ocr_lines: &[OcrLine],
    monitor: &MonitorGeometry,
) -> Vec<UiElement> {
    let mut elements = Vec::new();

    for el in atspi {
        if elements.len() >= 45 {
            break;
        }
        let cx = el.rect.x.saturating_add_unsigned(el.rect.width / 2);
        let cy = el.rect.y.saturating_add_unsigned(el.rect.height / 2);
        if cx < 0 || cy < 40 {
            continue;
        }
        let pt = frame_to_logical(cx as u32, cy as u32, monitor);
        elements.push(UiElement {
            id: elements.len() + 1,
            role: el.role.clone(),
            label: el.name.clone(),
            target: pt,
            rect: el.rect,
        });
    }

    for line in ocr_lines {
        if elements.len() >= 45 {
            break;
        }
        if line.y < 40 {
            continue;
        }
        let cx = line.x.saturating_add(line.width / 2);
        let cy = line.y.saturating_add(line.height / 2);
        let pt = frame_to_logical(cx, cy, monitor);
        let near_existing = elements.iter().any(|existing| {
            (existing.target.x - pt.x).abs() <= 24 && (existing.target.y - pt.y).abs() <= 16
        });
        if !near_existing {
            elements.push(UiElement {
                id: elements.len() + 1,
                role: "ocr".to_owned(),
                label: line.text.clone(),
                target: pt,
                rect: LogicalRect {
                    x: i32::try_from(line.x).unwrap_or(0),
                    y: i32::try_from(line.y).unwrap_or(0),
                    width: line.width,
                    height: line.height,
                },
            });
        }
    }

    elements
}

#[must_use]
pub fn resolve_semantic_element_click(
    transcript: &str,
    elements: &[UiElement],
) -> Option<LogicalPoint> {
    let normalized = normalize_stt_aliases(transcript);
    let lower = normalized
        .trim()
        .to_ascii_lowercase()
        .replace(['.', ',', '!', '?'], " ");
    let words: Vec<&str> = lower.split_whitespace().collect();
    let is_click_intent = words
        .iter()
        .any(|w| matches!(*w, "click" | "select" | "press" | "choose" | "tap" | "hit"));
    if !is_click_intent || elements.is_empty() {
        return None;
    }

    let ordinal = if words.iter().any(|w| matches!(*w, "first" | "1st")) {
        Some(0_usize)
    } else if words.iter().any(|w| matches!(*w, "second" | "2nd")) {
        Some(1_usize)
    } else if words.iter().any(|w| matches!(*w, "third" | "3rd")) {
        Some(2_usize)
    } else if words.iter().any(|w| matches!(*w, "fourth" | "4th")) {
        Some(3_usize)
    } else {
        None
    };

    let stop_words = [
        "vaansen",
        "please",
        "can",
        "you",
        "the",
        "on",
        "click",
        "select",
        "press",
        "choose",
        "tap",
        "hit",
        "first",
        "1st",
        "second",
        "2nd",
        "third",
        "3rd",
        "fourth",
        "4th",
        "profile",
        "button",
        "link",
        "tab",
        "named",
        "called",
        "and",
        "enter",
        "it",
        "in",
        "from",
        "screen",
        "playlist",
        "which",
        "was",
        "that",
        "channel",
        "youtube",
        "open",
        "play",
        "let",
        "me",
        "know",
        "then",
        "description",
        "video",
        "videos",
        "now",
        "once",
        "for",
        "with",
        "all",
    ];
    let query_tokens: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| !stop_words.contains(w) && w.len() >= 3)
        .collect();

    if query_tokens.is_empty() {
        return None;
    }

    let mut matches: Vec<&UiElement> = elements
        .iter()
        .filter(|el| {
            let label_lower = el.label.to_ascii_lowercase();
            query_tokens.iter().any(|tok| label_lower.contains(tok))
        })
        .collect();

    // Fallback: bigram Dice similarity >= 0.55 for STT proper-noun drift (e.g. quadichonal -> kodaikanal)
    if matches.is_empty() {
        matches = elements
            .iter()
            .filter(|el| {
                let label_lower = el.label.to_ascii_lowercase();
                label_lower.split_whitespace().any(|lw| {
                    let lw_clean = lw.trim_matches(|c: char| !c.is_ascii_alphanumeric());
                    query_tokens
                        .iter()
                        .any(|tok| bigram_similarity(tok, lw_clean) >= 0.55)
                })
            })
            .collect();
    }

    if matches.is_empty() {
        return None;
    }

    matches.sort_by_key(|el| (el.target.x, el.target.y));
    let idx = ordinal.unwrap_or(0).min(matches.len() - 1);
    Some(matches[idx].target)
}

fn bigram_similarity(a: &str, b: &str) -> f32 {
    if a.len() < 3 || b.len() < 3 {
        return if a == b { 1.0 } else { 0.0 };
    }
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    let a_bigrams: Vec<[u8; 2]> = a_bytes.windows(2).map(|w| [w[0], w[1]]).collect();
    let b_bigrams: Vec<[u8; 2]> = b_bytes.windows(2).map(|w| [w[0], w[1]]).collect();
    let mut hits = 0_usize;
    let mut used = vec![false; b_bigrams.len()];
    for ab in &a_bigrams {
        if let Some((idx, _)) = b_bigrams
            .iter()
            .enumerate()
            .find(|(i, bb)| !used[*i] && *bb == ab)
        {
            used[idx] = true;
            hits += 1;
        }
    }
    (2.0 * hits as f32) / ((a_bigrams.len() + b_bigrams.len()) as f32)
}

#[must_use]
pub fn is_click_request(transcript: &str) -> bool {
    let lower = transcript
        .trim()
        .to_ascii_lowercase()
        .replace(['.', ',', '!', '?'], " ");
    lower
        .split_whitespace()
        .any(|w| matches!(w, "click" | "select" | "press" | "choose" | "tap" | "hit"))
}

#[must_use]
pub fn resolve_semantic_click(
    transcript: &str,
    ocr_lines: &[OcrLine],
    monitor: &MonitorGeometry,
) -> Option<LogicalPoint> {
    let normalized = normalize_stt_aliases(transcript);
    let lower = normalized
        .trim()
        .to_ascii_lowercase()
        .replace(['.', ',', '!', '?'], " ");
    let words: Vec<&str> = lower.split_whitespace().collect();
    let is_click_intent = words
        .iter()
        .any(|w| matches!(*w, "click" | "select" | "press" | "choose" | "tap" | "hit"));
    if !is_click_intent || ocr_lines.is_empty() {
        return None;
    }

    let ordinal = if words.iter().any(|w| matches!(*w, "first" | "1st")) {
        Some(0_usize)
    } else if words.iter().any(|w| matches!(*w, "second" | "2nd")) {
        Some(1_usize)
    } else if words.iter().any(|w| matches!(*w, "third" | "3rd")) {
        Some(2_usize)
    } else if words.iter().any(|w| matches!(*w, "fourth" | "4th")) {
        Some(3_usize)
    } else {
        None
    };

    let stop_words = [
        "vaansen", "please", "can", "you", "the", "on", "click", "select", "press", "choose",
        "tap", "hit", "first", "1st", "second", "2nd", "third", "3rd", "fourth", "4th", "profile",
        "button", "link", "tab", "named", "called", "and", "enter", "it", "in",
    ];
    let query_tokens: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| !stop_words.contains(w) && w.len() >= 2)
        .collect();

    if query_tokens.is_empty() {
        return None;
    }

    let mut matches: Vec<&OcrLine> = ocr_lines
        .iter()
        .filter(|line| line.y >= 40) // skip GNOME top bar noise
        .filter(|line| {
            let text_lower = line.text.to_ascii_lowercase();
            query_tokens.iter().any(|tok| text_lower.contains(tok))
        })
        .collect();

    if matches.is_empty() {
        return None;
    }

    // Sort left-to-right, then top-to-bottom for deterministic ordinal selection.
    matches.sort_by_key(|l| (l.x, l.y));
    let idx = ordinal.unwrap_or(0).min(matches.len() - 1);
    let chosen = matches[idx];
    let cx = chosen.x.saturating_add(chosen.width / 2);
    let cy = chosen.y.saturating_add(chosen.height / 2);
    Some(frame_to_logical(cx, cy, monitor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_semantic_ocr_labels_and_ordinals() {
        let monitor = MonitorGeometry {
            logical_x: 0,
            logical_y: 0,
            logical_width: 1920,
            logical_height: 1200,
            physical_width: 2560,
            physical_height: 1600,
            scale_factor: 1.3333,
        };
        let lines = vec![
            OcrLine {
                text: "Nithin".to_owned(),
                x: 1100,
                y: 900,
                width: 80,
                height: 30,
            },
            OcrLine {
                text: "Nithin".to_owned(),
                x: 1400,
                y: 900,
                width: 80,
                height: 30,
            },
            OcrLine {
                text: "Guest mode".to_owned(),
                x: 700,
                y: 1200,
                width: 120,
                height: 40,
            },
        ];

        let guest = resolve_semantic_click("Click Guest mode", &lines, &monitor).expect("guest");
        // (760, 1220) in 2560x1600 => (570, 915) in 1920x1200
        assert_eq!(guest, LogicalPoint { x: 570, y: 915 });

        let second_nithin =
            resolve_semantic_click("Select the second Nithin profile", &lines, &monitor)
                .expect("second");
        // (1440, 915) in 2560x1600 => (1080, 686) in 1920x1200
        assert_eq!(second_nithin, LogicalPoint { x: 1080, y: 686 });
    }
}
