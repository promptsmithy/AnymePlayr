//! Episode and option detection on page data collected from real sites
//! (trimmed): numbered episode buttons without links, server buttons, Sub/Dub.

use anymeplayr_core::episode::{Page, Target, analyze};

fn load(name: &str) -> Page {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn episode_buttons_servers_and_sub_dub() {
    let info = analyze(&load("episode-buttons-page.json"), &[]);
    let ep = &info.episode;
    assert_eq!(ep.number, Some(1));
    assert_eq!(ep.title, "ONE PIECE Episode 1 English Sub/Dub");
    assert_eq!(ep.show, "ONE PIECE");
    assert_eq!(
        ep.name.as_deref(),
        Some("I`m Luffy! The Man Who`s Gonna Be King of the Pirates!")
    );
    // Next = the "2." button (index 31), not a guessed URL; no previous.
    assert_eq!(ep.next, Some(Target::Click { index: 31 }));
    assert_eq!(ep.prev, None);

    let labels: Vec<Vec<&str>> = info
        .options
        .iter()
        .map(|g| g.items.iter().map(|i| i.label.as_str()).collect())
        .collect();
    assert_eq!(
        labels,
        [
            vec!["Sub", "Dub"],
            vec![
                "NOVA", "SKY", "LUNA", "Vega", "Lyra", "Mira", "Juno", "Rhea"
            ]
        ]
    );
    let selected: Vec<&str> = info
        .options
        .iter()
        .flat_map(|g| {
            g.items
                .iter()
                .filter(|i| i.current)
                .map(|i| i.label.as_str())
        })
        .collect();
    assert_eq!(selected, ["Sub", "NOVA"]);
    // "Sub Dub" (the text before the servers) is not a useful label.
    assert_eq!(info.options[1].label, "");
}
