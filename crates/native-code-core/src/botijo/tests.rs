//! `golden.json.gz` holds what botijo 0.4.0 itself draws and how it moves:
//! names and their traits, drawings of `renderBotijo` and frames of its engine.
use super::*;
use serde_json::Value;
use std::{collections::HashSet, io::Read, sync::LazyLock};

static GOLDEN: LazyLock<Value> = LazyLock::new(|| {
    let mut text = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("golden.json.gz")[..])
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
});

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().unwrap()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}

fn color_of(text: &str) -> u32 {
    match text.strip_prefix('#') {
        Some(hex) => u32::from_str_radix(hex, 16).unwrap(),
        None => COLORS.iter().find(|(id, _)| *id == text).unwrap().1,
    }
}

fn look_of(options: &Value) -> Look {
    Look {
        traits: Traits {
            shape: Shape::from_id(text(options, "shape")).unwrap(),
            eyes: Eyes::from_id(text(options, "eyes")).unwrap(),
            color: color_of(text(options, "color")),
            ..traits_of(text(options, "name"))
        },
        finish: Finish::from_id(text(options, "finish")).unwrap(),
        state: State::from_id(text(options, "state")).unwrap(),
        badge: options["badge"]
            .as_str()
            .and_then(|id| Badge::ALL.into_iter().find(|badge| badge.id() == id)),
        small: options["size"].as_f64().unwrap() < 48.,
        glass_ink: 0,
    }
}

#[test]
fn names_turn_into_the_same_traits_as_the_original() {
    for traits in list(&GOLDEN, "traits") {
        let name = text(traits, "name");
        let ours = traits_of(name);
        assert_eq!(ours.shape.id(), text(traits, "shape"), "{name}");
        assert_eq!(ours.eyes.id(), text(traits, "eyes"), "{name}");
        assert_eq!(ours.color, color_of(text(traits, "color")), "{name}");
        for (ours, key) in [
            (ours.gap, "gap"),
            (ours.side, "side"),
            (ours.phase, "phase"),
        ] {
            assert!((ours - traits[key].as_f64().unwrap()).abs() < 1e-12);
        }
    }
}

/// A tag, and its attributes in order.
type Element = (String, Vec<(String, String)>);

fn elements(svg: &str) -> Vec<Element> {
    svg.split('<')
        .skip(2)
        .map(|tag| {
            let tag = tag.trim_end_matches('>').trim_end_matches('/');
            let (name, rest) = tag.split_once(' ').unwrap_or((tag, ""));
            let mut parts = rest.split('"');
            let mut attributes = Vec::new();
            while let (Some(key), Some(value)) = (parts.next(), parts.next()) {
                let key = key.trim().trim_end_matches('=');
                if !matches!(key, "data-b" | "pointer-events") {
                    let value = match value {
                        "#fff" => "#ffffff",
                        "#000" => "#000000",
                        value => value,
                    };
                    attributes.push((key.to_owned(), value.to_owned()));
                }
            }
            if name == "stop" && !attributes.iter().any(|(key, _)| key == "stop-opacity") {
                attributes.push(("stop-opacity".to_owned(), "1".to_owned()));
            }
            attributes.sort();
            (name.to_owned(), attributes)
        })
        .filter(|(_, attributes)| !attributes.contains(&("d".to_owned(), String::new())))
        .collect()
}

/// Splits text into numbers and whatever is between them.
fn pieces(text: &str) -> (Vec<f64>, String) {
    let mut numbers = Vec::new();
    let mut rest = String::new();
    let mut number = String::new();
    for char in text.chars().chain([' ']) {
        let continues = match char {
            '0'..='9' => true,
            '.' => !number.contains('.'),
            '-' => number.is_empty(),
            _ => false,
        };
        if !continues && !number.is_empty() {
            match number.parse() {
                Ok(value) => {
                    numbers.push(value);
                    rest.push('0');
                }
                Err(_) => rest += &number,
            }
            number.clear();
        }
        match char {
            '0'..='9' | '.' | '-' => number.push(char),
            ' ' | ',' => {}
            char => rest.push(char),
        }
    }
    (numbers, rest)
}

fn assert_same(ours: &str, theirs: &str, context: &str) {
    if ours.starts_with('#') {
        return assert_eq!(ours, theirs, "{context}");
    }
    let (ours_numbers, ours_rest) = pieces(ours);
    let (numbers, rest) = pieces(theirs);
    assert_eq!(ours_rest, rest, "{context}: {ours} / {theirs}");
    assert_eq!(ours_numbers.len(), numbers.len(), "{context}");
    for (ours, theirs) in ours_numbers.iter().zip(&numbers) {
        assert!(
            (ours - theirs).abs() < 0.0111,
            "{context}: {ours} / {theirs}"
        );
    }
}

#[test]
fn draws_what_the_original_draws() {
    for case in list(&GOLDEN, "cases") {
        let context = ["name", "finish", "state", "shape"]
            .map(|key| text(case, key))
            .join(" ");
        let svg = text(case, "svg");
        let id = svg.split("id=\"").nth(1).unwrap();
        let id = id.split_once('-').unwrap().0;
        let theirs = svg.replace(&format!("{id}-"), "b-");
        let theirs = theirs.replace("currentColor", "#000000");
        let ours = look_of(case).still().portrait();
        let (ours, theirs) = (elements(&ours), elements(&theirs));
        for (index, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
            let context = format!("{context}, element {index} {}", theirs.0);
            assert_eq!(ours.0, theirs.0, "{context}");
            let keys = |element: &Element| -> Vec<String> {
                element.1.iter().map(|(key, _)| key.clone()).collect()
            };
            assert_eq!(keys(ours), keys(theirs), "{context}");
            for ((key, ours), (_, theirs)) in ours.1.iter().zip(&theirs.1) {
                assert_same(ours, theirs, &format!("{context} {key}"));
            }
        }
        assert_eq!(ours.len(), theirs.len(), "{context}");
    }
}

#[test]
fn moves_the_way_the_original_moves() {
    for trace in list(&GOLDEN, "traces") {
        let mut puppet = Puppet::new(look_of(trace));
        let mut frames = list(trace, "frames").iter();
        for step in 0..1100 {
            for order in list(trace, "script") {
                if order[2].as_u64().unwrap() * 2 != step {
                    continue;
                }
                let value = &order[1];
                let mut look = *puppet.look();
                match order[0].as_str().unwrap() {
                    "hover" => puppet.hovered = value.as_bool().unwrap(),
                    "press" => puppet.pressed = value.as_f64(),
                    "level" => puppet.level = value.as_f64(),
                    "attention" => {
                        puppet.attention = value
                            .as_array()
                            .map(|at| [at[0].as_f64().unwrap(), at[1].as_f64().unwrap()]);
                    }
                    "act" => puppet.play(
                        Gesture::ALL
                            .into_iter()
                            .find(|gesture| Some(gesture.id()) == value.as_str())
                            .unwrap(),
                    ),
                    "state" => look.state = State::from_id(value.as_str().unwrap()).unwrap(),
                    "shape" => {
                        look.traits.shape = Shape::from_id(value.as_str().unwrap()).unwrap();
                    }
                    "color" => look.traits.color = color_of(value.as_str().unwrap()),
                    other => panic!("{other}"),
                }
                puppet.direct(look);
            }
            puppet.advance(1. / 120.);
            if step % 20 != 19 {
                continue;
            }
            let frame = frames.next().unwrap();
            let context = format!("{} at step {step}", text(trace, "name"));
            for channel in pose::Channel::ALL {
                let theirs = frame["pose"][channel.id()].as_f64().unwrap();
                let ours = puppet.pose().get(*channel);
                assert!(
                    (ours - theirs).abs() < 1e-6,
                    "{context}, {}: {ours} / {theirs}",
                    channel.id()
                );
            }
            let shot = puppet.shot();
            assert!((shot.dent.depth - frame["dent"].as_f64().unwrap()).abs() < 1e-6);
            assert!(
                (shot.mold.room - frame["room"].as_f64().unwrap()).abs() < 1e-6,
                "{context}"
            );
            for axis in 0..2 {
                let theirs = frame["lag"][axis].as_f64().unwrap();
                assert!((shot.lag[axis] - theirs).abs() < 1e-6, "{context}");
            }
        }
        assert!(!puppet.is_performing() || frames.next().is_none());
    }
}

const BEFORE: [&str; 43] = [
    "ghost",
    "cat",
    "rocket",
    "brain",
    "star",
    "cloud",
    "egg",
    "book",
    "shield",
    "bunny",
    "blob",
    "mochi",
    "bean",
    "sprout",
    "pebble",
    "puff",
    "invader",
    "robot",
    "skull",
    "crab",
    "mushroom",
    "dino",
    "frog",
    "plush:nexo",
    "plush:vita",
    "plush:cloe",
    "plush:malu",
    "plush:yoshi",
    "plush:fred",
    "flat:circle",
    "flat:pebble",
    "flat:squircle",
    "flat:capsule",
    "flat:triangle",
    "flat:hexagon",
    "flat:cloud",
    "flat:droplet",
    "flat:square",
    "flat:diamond",
    "flat:pentagon",
    "flat:ghost",
    "flat:jellyfish",
    "flat:octopus",
];

#[test]
fn every_mascot_ever_saved_is_a_different_botijo() {
    let mut seen = HashSet::new();
    for id in BEFORE {
        let identity = Identity::from_id(id).unwrap_or_else(|| panic!("{id}"));
        assert!(seen.insert(identity), "{id} looks like another one");
        assert_eq!(Identity::from_id(&identity.id()), Some(identity), "{id}");
    }
    for (id, _) in CAST {
        assert_eq!(Identity::from_id(id).unwrap().id(), id);
    }
    for id in ["nexo", "circle", "octopus"] {
        assert!(Identity::from_id(id).is_some(), "{id} was saved bare too");
    }
}

#[test]
fn expressions_become_moods() {
    let before = [
        "neutral",
        "attentive",
        "surprised",
        "excited",
        "happy",
        "laughing",
        "angry",
        "sad",
        "scared",
        "confused",
        "shy",
        "wary",
        "curious",
        "proud",
        "unimpressed",
        "sleepy",
    ];
    let moods: HashSet<_> = before
        .iter()
        .map(|id| Identity::from_id(&format!("plush:nexo~{id}")).unwrap().mood)
        .collect();
    assert_eq!(moods.len(), before.len());
    assert!(moods.contains(&None));
    for state in State::ALL {
        let identity = Identity {
            mood: (state != State::Idle).then_some(state),
            ..CAST[0].1
        };
        assert_eq!(Identity::from_id(&identity.id()), Some(identity));
    }
}

#[test]
fn any_identity_survives_being_saved() {
    for shape in Shape::ALL {
        for eyes in Eyes::ALL {
            for finish in Finish::ALL {
                let identity = Identity {
                    shape,
                    eyes,
                    finish,
                    mood: Some(State::Listening),
                };
                let id = identity.id();
                assert!(id.len() <= 64, "{id}");
                assert_eq!(Identity::from_id(&id), Some(identity));
            }
        }
    }
    for id in [
        "",
        "missing",
        "botijo:",
        "botijo:cat/pill",
        // Moods take `~`; a fourth `/` segment is an invalid id, not a mood.
        "botijo:cat/pill/gloss/more",
        "botijo:cat/pill/wood",
        "flat:nexo",
    ] {
        assert_eq!(Identity::from_id(id), None, "{id}");
    }
    assert_eq!(Identity::from_name("Atlas"), Identity::from_name("Atlas"));
    assert_ne!(Identity::from_name("Atlas"), Identity::from_name("Marea"));
}

#[test]
fn what_nobody_can_tell_is_not_drawn_again() {
    let look = Look {
        traits: CAST[1].1.traits(0x0091ff),
        finish: Finish::Gloss,
        state: State::Idle,
        badge: None,
        small: true,
        glass_ink: 0,
    };
    let mut puppet = Puppet::new(look);
    let before = puppet.shot();
    assert_eq!(puppet.shot().drift_from(&before), 0.);
    puppet.advance(1. / 60.);
    assert!(puppet.shot().drift_from(&before) < 1.);
    puppet.play(Gesture::Hop);
    puppet.advance(0.2);
    assert!(puppet.shot().drift_from(&before) > 1.);
    puppet.direct(Look {
        badge: Some(Badge::Dot),
        ..look
    });
    assert_eq!(puppet.shot().drift_from(&before), f64::INFINITY);
}
