use agent_types::{ActionIntent, AgentMode, ModifierKey};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FastPathAction {
    Abort,
    Pause,
    ToggleLocalOnly,
    SetMode(AgentMode),
    VolumeDelta(i32),
    ToggleMute,
    Intent(ActionIntent),
    Plan(Vec<ActionIntent>),
}

#[must_use]
pub fn normalize_stt_aliases(transcript: &str) -> String {
    let mut out = transcript.to_owned();
    for (bad, good) in [
        ("methane", "Nithin"),
        ("nitin", "Nithin"),
        ("drive more", "drive mode"),
        ("guide more", "guide mode"),
        ("sivantana", "Vaansen"),
        ("vanshan", "Vaansen"),
        ("vannsen", "Vaansen"),
        ("vansen", "Vaansen"),
    ] {
        // Case-insensitive whole-word style replacement for common Whisper drift
        let lower = out.to_ascii_lowercase();
        if let Some(idx) = lower.find(bad) {
            out.replace_range(idx..idx + bad.len(), good);
        }
    }
    out
}

#[must_use]
pub fn is_filler_fragment(transcript: &str) -> bool {
    let normalized = normalize_stt_aliases(transcript);
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return true;
    }
    let cleaned = trimmed
        .to_ascii_lowercase()
        .replace(['.', ',', '!', '?', '\''], "");
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.is_empty() {
        return true;
    }
    if trimmed.ends_with("...") && words.len() <= 3 {
        return true;
    }
    let joined = words.join(" ");
    matches!(
        joined.as_str(),
        "uh" | "um"
            | "hmm"
            | "see uh"
            | "with the"
            | "vaansen"
            | "thank you"
            | "thank you very much"
            | "thanks"
            | "thanks for watching"
            | "thank you for watching"
            | "thank you very much for watching see you next time"
            | "see you next time"
            | "youre welcome"
            | "hey darling"
            | "darling"
    )
}

/// Filters out short ambient noise / conversational fragments ("So.", "You know?", "1,000.")
/// so they never trigger heavy VLM calls unless the wake-word or a real command/question verb is present.
#[must_use]
pub fn is_actionable_utterance(transcript: &str) -> bool {
    let normalized = normalize_stt_aliases(transcript).to_ascii_lowercase();
    let words: Vec<&str> = normalized
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 5 {
        return true;
    }
    const TRIGGER_WORDS: &[&str] = &[
        "vaansen", "open", "close", "click", "select", "press", "choose", "tap", "scroll", "play",
        "search", "type", "write", "what", "where", "which", "who", "how", "can", "see", "screen",
        "next", "previous", "prev", "mode", "stop", "abort", "pause", "terminal", "files",
        "chrome", "edge", "youtube",
    ];
    words.iter().any(|w| TRIGGER_WORDS.contains(w))
}

#[must_use]
pub fn match_fast_path(transcript: &str) -> Option<FastPathAction> {
    let mut norm = normalize_stt_aliases(transcript)
        .trim()
        .to_ascii_lowercase()
        .replace(['.', ',', '!', '?'], " ");
    for filler in [
        "vaansen",
        "please",
        "can you",
        "could you",
        "switch to",
        "go to",
        "okay",
        "ok",
        "hey",
        "now",
    ] {
        norm = norm.replace(filler, " ");
    }
    let norm = norm.split_whitespace().collect::<Vec<_>>().join(" ");

    // Confidence-gated mode switches: only match exact standalone mode phrases
    // so "open chrome and select guest mode" never accidentally flips to Guide mode.
    match norm.as_str() {
        "stop" | "abort" | "cancel" => return Some(FastPathAction::Abort),
        "pause" | "hold on" => return Some(FastPathAction::Pause),
        "local only" | "pure local" => return Some(FastPathAction::ToggleLocalOnly),
        "guide mode" => return Some(FastPathAction::SetMode(AgentMode::Guide)),
        "dry run mode" | "dry-run mode" => return Some(FastPathAction::SetMode(AgentMode::DryRun)),
        "drive mode" | "drive" => return Some(FastPathAction::SetMode(AgentMode::Drive)),
        "scroll down" => {
            return Some(FastPathAction::Intent(ActionIntent::Scroll {
                delta_x: 0,
                delta_y: -5,
            }));
        }
        "scroll up" => {
            return Some(FastPathAction::Intent(ActionIntent::Scroll {
                delta_x: 0,
                delta_y: 5,
            }));
        }
        "open terminal" | "open that terminal" | "open the terminal" | "show terminal" => {
            return Some(FastPathAction::Intent(ActionIntent::OpenApp {
                app_id: "org.gnome.Ptyxis".to_owned(),
            }));
        }
        "open files" | "open that files" | "open the files" => {
            return Some(FastPathAction::Intent(ActionIntent::OpenApp {
                app_id: "org.gnome.Nautilus".to_owned(),
            }));
        }
        "open chrome" | "open google chrome" => {
            return Some(FastPathAction::Intent(ActionIntent::OpenApp {
                app_id: "google-chrome".to_owned(),
            }));
        }
        "open edge" | "open microsoft edge" => {
            return Some(FastPathAction::Intent(ActionIntent::OpenApp {
                app_id: "microsoft-edge".to_owned(),
            }));
        }
        "next workspace" => {
            return Some(FastPathAction::Intent(ActionIntent::SwitchWorkspace {
                delta: 1,
            }));
        }
        "previous workspace" | "prev workspace" => {
            return Some(FastPathAction::Intent(ActionIntent::SwitchWorkspace {
                delta: -1,
            }));
        }
        "mute" => return Some(FastPathAction::ToggleMute),
        "volume up" => return Some(FastPathAction::VolumeDelta(5)),
        "volume down" => return Some(FastPathAction::VolumeDelta(-5)),
        _ => {}
    }

    // Deterministic multi-step browser YouTube macro:
    // e.g. "open microsoft edge and play youtube with vj siddhu vlogs"
    let browser_play_media = (norm.contains("edge") || norm.contains("chrome"))
        && norm.contains("play")
        && (norm.contains("video")
            || norm.contains("vlog")
            || norm.contains("vlogs")
            || norm.contains("song")
            || norm.contains("songs")
            || norm.contains("music")
            || norm.contains("trending"));
    if (norm.contains("youtube") && (norm.contains("play") || norm.contains("search")))
        || browser_play_media
        || norm.starts_with("search for ")
        || norm.starts_with("search ")
    {
        let app_id = if norm.contains("chrome") {
            Some("google-chrome".to_owned())
        } else if norm.contains("edge") {
            Some("microsoft-edge".to_owned())
        } else {
            None
        };
        let query = extract_youtube_query(&norm);
        let url = if query.is_empty() {
            "https://www.youtube.com".to_owned()
        } else {
            format!(
                "https://www.youtube.com/results?search_query={}",
                query.replace(' ', "+")
            )
        };
        let mut steps = Vec::new();
        if let Some(id) = app_id {
            steps.push(ActionIntent::OpenApp { app_id: id });
        }
        steps.extend([
            ActionIntent::KeyChord {
                modifiers: vec![ModifierKey::Ctrl],
                key: "l".to_owned(),
            },
            ActionIntent::TypeText {
                text: url,
                sensitive: false,
            },
            ActionIntent::KeyChord {
                modifiers: Vec::new(),
                key: "Return".to_owned(),
            },
        ]);
        return Some(FastPathAction::Plan(steps));
    }

    None
}

fn extract_youtube_query(norm: &str) -> String {
    let stop = [
        "vaansen",
        "i",
        "asked",
        "you",
        "itself",
        "open",
        "opened",
        "the",
        "a",
        "any",
        "some",
        "start",
        "then",
        "recent",
        "to",
        "microsoft",
        "edge",
        "google",
        "chrome",
        "and",
        "play",
        "played",
        "search",
        "youtube",
        "on",
        "with",
        "for",
        "channel",
        "that",
        "in",
        "from",
        "click",
        "latest",
        "video",
        "videos",
        "watching",
    ];
    norm.split_whitespace()
        .filter(|w| !stop.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

#[must_use]
pub fn normalize_app_id(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "files" | "file-manager" | "file-system" | "nautilus" | "org.gnome.nautilus" => {
            "org.gnome.Nautilus".to_owned()
        }
        "terminal" | "gnome-terminal" | "org.gnome.terminal" | "ptyxis" | "org.gnome.ptyxis" => {
            "org.gnome.Ptyxis".to_owned()
        }
        "chrome" | "google-chrome" => "google-chrome".to_owned(),
        "edge" | "microsoft-edge" => "microsoft-edge".to_owned(),
        _ => trimmed.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_deterministic_tier1_commands_and_browser_macro() {
        assert_eq!(match_fast_path("  Stop! "), Some(FastPathAction::Abort));
        assert_eq!(
            match_fast_path("okay vaansen, switch to guide mode please"),
            Some(FastPathAction::SetMode(AgentMode::Guide))
        );
        // Must NOT trigger SetMode(Guide) on a profile-selection phrase
        assert_eq!(
            match_fast_path("open google chrome and select guest mode"),
            None
        );
        assert_eq!(
            normalize_stt_aliases("select the second methane profile"),
            "select the second Nithin profile"
        );

        let yt = match_fast_path("Open Microsoft Edge and play YouTube with VJ Siddhu vlogs");
        assert!(matches!(yt, Some(FastPathAction::Plan(ref steps)) if steps.len() == 4));

        let yt2 =
            match_fast_path("Open Microsoft Edge and start to play any Samsung songs in YouTube.");
        assert!(matches!(
            yt2,
            Some(FastPathAction::Plan(ref steps))
                if matches!(&steps[2], ActionIntent::TypeText { text, .. } if text == "https://www.youtube.com/results?search_query=samsung+songs")
        ));

        let yt3 = match_fast_path(
            "Click on Microsoft Edge and play the latest video from the VJ Siddhu vlogs.",
        );
        assert!(matches!(
            yt3,
            Some(FastPathAction::Plan(ref steps))
                if matches!(&steps[2], ActionIntent::TypeText { text, .. } if text == "https://www.youtube.com/results?search_query=vj+siddhu+vlogs")
        ));

        assert!(is_filler_fragment("See, uh..."));
        assert!(is_filler_fragment("Vansen."));
        assert!(is_filler_fragment("Thank you very much."));
        assert!(is_filler_fragment(
            "Thank you very much for watching, see you next time."
        ));
        assert!(!is_filler_fragment("Open Chrome."));
        assert_eq!(match_fast_path("summarize this email"), None);
    }
}
