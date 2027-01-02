//! What a phone and the computer it controls tell each other.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use url::Url;

/// All a phone can do: press the player's buttons, and start an episode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum Command {
    /// Nothing: still there.
    Here,
    PlayPause,
    /// The video goes on somewhere else.
    Pause,
    Seek {
        to: f64,
    },
    SeekBy {
        by: f64,
    },
    Volume {
        to: f64,
    },
    Mute,
    Skip,
    Next,
    Prev,
    /// Another choice for one of the player's settings; both are ids from
    /// [`State::settings`].
    Choose {
        setting: String,
        choice: String,
    },
    Fullscreen,
    /// Play an entry of the phone's Continue watching list.
    Watch(Watch),
}

/// An episode's page on a website, and where to go on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watch {
    pub show: String,
    pub number: Option<f64>,
    pub name: Option<String>,
    pub page_url: String,
    pub next_url: Option<String>,
    pub position: f64,
    pub duration: f64,
}

impl Watch {
    fn checked(mut self) -> Option<Self> {
        let website = |u: &str| {
            u.len() <= 2000 && Url::parse(u).is_ok_and(|u| crate::netguard::is_public_http(&u))
        };
        if !website(&self.page_url) || !self.next_url.as_deref().is_none_or(website) {
            return None;
        }
        for n in [self.position, self.duration, self.number.unwrap_or(0.0)] {
            if !(0.0..=1e6).contains(&n) {
                return None;
            }
        }
        cut(&mut self.show, 200);
        if let Some(name) = &mut self.name {
            cut(name, 200);
        }
        Some(self)
    }
}

impl Command {
    /// The command with sound values, or nothing.
    pub fn checked(self) -> Option<Self> {
        const LONGEST: f64 = 24.0 * 3600.0;
        Some(match self {
            Command::Seek { to } if to.is_finite() => Command::Seek {
                to: to.clamp(0.0, LONGEST),
            },
            Command::SeekBy { by } if by.is_finite() => Command::SeekBy {
                by: by.clamp(-600.0, 600.0),
            },
            Command::Volume { to } if to.is_finite() => Command::Volume {
                to: to.clamp(0.0, 1.0),
            },
            Command::Seek { .. } | Command::SeekBy { .. } | Command::Volume { .. } => return None,
            Command::Choose { setting, choice } if setting.len().max(choice.len()) > 200 => {
                return None;
            }
            Command::Watch(w) => Command::Watch(w.checked()?),
            other => other,
        })
    }
}

/// What the player shows, for the phone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub title: String,
    pub show: String,
    /// An episode is being opened: no player yet.
    pub loading: bool,
    pub playing: bool,
    pub time: f64,
    pub duration: f64,
    pub volume: f64,
    pub muted: bool,
    /// What the Skip button says now.
    pub skip: String,
    pub has_next: bool,
    pub has_prev: bool,
    pub fullscreen: bool,
    pub settings: Vec<Setting>,
    /// The episode, to go on with it on the phone.
    pub watch: Option<Watch>,
}

/// One of the player's settings, such as quality or subtitles.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub id: String,
    pub name: String,
    /// Id of the choice that's on now.
    pub now: String,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// All settings together, as JSON.
const MOST_SETTINGS: usize = 24_000;

fn cut(text: &mut String, most: usize) {
    if let Some((at, _)) = text.char_indices().nth(most) {
        text.truncate(at);
    }
}

impl State {
    /// Short enough to send, and only real numbers.
    pub fn checked(mut self) -> Self {
        for text in [&mut self.title, &mut self.show] {
            cut(text, 150);
        }
        cut(&mut self.skip, 30);
        for n in [&mut self.time, &mut self.duration, &mut self.volume] {
            if !n.is_finite() || *n < 0.0 {
                *n = 0.0;
            }
        }
        for s in &mut self.settings {
            cut(&mut s.name, 40);
            s.choices.retain(|c| c.id.len() <= 200);
            s.choices.truncate(60);
            for c in &mut s.choices {
                cut(&mut c.label, 50);
            }
        }
        self.watch = self.watch.and_then(Watch::checked);
        let mut room = MOST_SETTINGS;
        self.settings.retain(|s| {
            let size = serde_json::to_string(s).map_or(usize::MAX, |t| t.len());
            let fits = size <= room;
            if fits {
                room -= size;
            }
            fits
        });
        self
    }
}

/// An address in the home network (or this device), not on the internet.
pub fn is_home(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_home(v4.into()),
            None => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
        },
    }
}

/// A name as another device gives it: one short line.
pub fn clean_name(name: &str) -> String {
    let mut out: String = name.chars().filter(|c| !c.is_control()).collect();
    cut(&mut out, 40);
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sound_commands() {
        let read = |s| serde_json::from_str::<Command>(s).ok()?.checked();
        assert_eq!(read(r#"{"do":"playPause"}"#), Some(Command::PlayPause));
        let seek = read(r#"{"do":"seek","to":-4}"#);
        assert_eq!(seek, Some(Command::Seek { to: 0.0 }));
        let loud = read(r#"{"do":"volume","to":9}"#);
        assert_eq!(loud, Some(Command::Volume { to: 1.0 }));
        assert_eq!(Command::SeekBy { by: f64::NAN }.checked(), None);
        assert_eq!(read(r#"{"do":"open","url":"https://ex.com"}"#), None);
        let long = Command::Choose {
            setting: "quality".into(),
            choice: "x".repeat(201),
        };
        assert_eq!(long.checked(), None);
    }

    #[test]
    fn only_websites() {
        let watch = |page: &str| {
            let text = format!(
                r#"{{"do":"watch","show":"A","number":2,"name":null,"pageUrl":"{page}","nextUrl":null,"position":5,"duration":900}}"#
            );
            serde_json::from_str::<Command>(&text).unwrap().checked()
        };
        assert!(watch("https://ex.com/a-episode-2").is_some());
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://192.168.1.1/",
            "http://localhost:3000/",
            "nothing",
        ] {
            assert_eq!(watch(bad), None, "{bad}");
            // Nor from the computer to the phone.
            let text = format!(
                r#"{{"watch":{{"show":"A","pageUrl":"{bad}","position":5,"duration":900}}}}"#
            );
            let state: State = serde_json::from_str(&text).unwrap();
            assert!(state.watch.is_some() && state.checked().watch.is_none());
        }
    }

    #[test]
    fn a_state_that_fits() {
        let setting = |choices| Setting {
            choices: vec![
                Choice {
                    id: "1".into(),
                    label: "é".repeat(500),
                };
                choices
            ],
            ..Default::default()
        };
        let s = State {
            title: "é".repeat(5000),
            time: f64::NAN,
            settings: [vec![setting(3)], vec![setting(500); 50], vec![setting(2)]].concat(),
            ..Default::default()
        };
        let s = s.checked();
        assert_eq!(s.time, 0.0);
        assert!(serde_json::to_string(&s).unwrap().len() < 30_000);
        assert_eq!(s.settings[0].choices.len(), 3);
        assert_eq!(s.settings.last().unwrap().choices.len(), 2);
    }

    #[test]
    fn home_addresses() {
        for (ip, home) in [
            ("192.168.1.4", true),
            ("10.0.0.2", true),
            ("169.254.3.3", true),
            ("fe80::1", true),
            ("::ffff:192.168.1.4", true),
            ("8.8.8.8", false),
            ("2001:4860:4860::8888", false),
        ] {
            assert_eq!(is_home(ip.parse().unwrap()), home, "{ip}");
        }
        assert_eq!(clean_name(" My\nphone "), "Myphone");
    }
}
