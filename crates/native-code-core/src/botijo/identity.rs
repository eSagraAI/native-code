//! Who a Bot is, as the short text its mascot is saved as:
//!
//! - `<cast>`, one of the sixteen characters of [`CAST`], such as `ghost`.
//! - `botijo:<shape>/<eyes>/<finish>`, any other one.
//!
//! Both take an optional `~<mood>`, the state it rests in; `~` is the only
//! mood syntax, so a fourth `/` segment (`botijo:<shape>/<eyes>/<finish>/x`)
//! is rejected as an unknown id. The ids of the two avatar systems that came
//! before resolve to a Botijo of their own.
use super::{
    traits::{hash, traits_of, Traits},
    Eyes, Finish, Shape, State,
};
use Eyes::*;
use Finish::*;

const PREFIX: &str = "botijo:";
const MOOD: char = '~';

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Identity {
    pub shape: Shape,
    pub eyes: Eyes,
    pub finish: Finish,
    /// What it does while there is nothing else to do.
    pub mood: Option<State>,
}

type Entry = (&'static str, Identity);

const fn cast(id: &'static str, shape: Shape, eyes: Eyes, finish: Finish) -> Entry {
    (
        id,
        Identity {
            shape,
            eyes,
            finish,
            mood: None,
        },
    )
}

/// The characters to pick from, in the order of
/// [`MASCOTS`](crate::project_appearance::MASCOTS).
pub const CAST: [Entry; 16] = [
    cast("ghost", Shape::Ghost, Pill, Gloss),
    cast("cat", Shape::Cat, Pill, Gloss),
    cast("rocket", Shape::Drop, Tall, Gloss),
    cast("brain", Shape::Clover, Oval, Gloss),
    cast("star", Shape::Star, Pill, Gloss),
    cast("cloud", Shape::Cloud, Pill, Gloss),
    cast("egg", Shape::Egg, Oval, Gloss),
    cast("book", Shape::Squircle, Block, Gloss),
    cast("shield", Shape::Hexagon, Block, Gloss),
    cast("bunny", Shape::Bunny, Pill, Gloss),
    cast("blob", Shape::Pebble, Big, Plush),
    cast("mochi", Shape::Squircle, Dot, Plush),
    cast("bean", Shape::Pill, Oval, Plush),
    cast("sprout", Shape::Flower, Pill, Plush),
    cast("pebble", Shape::Pebble, Pill, Plush),
    cast("puff", Shape::Cloud, Big, Fuzz),
];

/// The pixel sprites of the first releases.
const SPRITES: [Entry; 7] = [
    cast("invader", Shape::Hexagon, Block, Matte),
    cast("robot", Shape::Squircle, Block, Matte),
    cast("skull", Shape::Egg, Big, Matte),
    cast("crab", Shape::Flower, Dot, Matte),
    cast("mushroom", Shape::Drop, Dot, Matte),
    cast("dino", Shape::Pebble, Oval, Matte),
    cast("frog", Shape::Bear, Big, Matte),
];

/// Saved as `flat:<shape>` up to 0.9.3.
const FLAT: [Entry; 14] = [
    cast("circle", Shape::Circle, Pill, Flat),
    cast("pebble", Shape::Pebble, Pill, Flat),
    cast("squircle", Shape::Squircle, Pill, Flat),
    cast("capsule", Shape::Pill, Pill, Flat),
    cast("triangle", Shape::Triangle, Pill, Flat),
    cast("hexagon", Shape::Hexagon, Pill, Flat),
    cast("cloud", Shape::Cloud, Pill, Flat),
    cast("droplet", Shape::Drop, Pill, Flat),
    cast("square", Shape::Squircle, Block, Flat),
    cast("diamond", Shape::Diamond, Pill, Flat),
    cast("pentagon", Shape::Hexagon, Block, Flat),
    cast("ghost", Shape::Ghost, Pill, Flat),
    cast("jellyfish", Shape::Clover, Pill, Flat),
    cast("octopus", Shape::Flower, Pill, Flat),
];

/// Saved as `plush:<character>` up to 0.9.3.
const PLUSH: [Entry; 6] = [
    cast("nexo", Shape::Squircle, Pill, Plush),
    cast("vita", Shape::Hexagon, Pill, Plush),
    cast("cloe", Shape::Triangle, Pill, Plush),
    cast("malu", Shape::Circle, Pill, Plush),
    cast("yoshi", Shape::Pill, Pill, Plush),
    cast("fred", Shape::Hexagon, Big, Plush),
];

fn find(entries: &[Entry], id: &str) -> Option<Identity> {
    entries
        .iter()
        .find_map(|(name, identity)| (*name == id).then_some(*identity))
}

/// A state, or an expression of the avatars that came before.
fn mood_of(id: &str) -> Option<State> {
    match id {
        "neutral" => None,
        "attentive" => Some(State::Listening),
        "wary" => Some(State::Warning),
        "curious" => Some(State::Searching),
        "proud" => Some(State::Success),
        "unimpressed" => Some(State::Waiting),
        "sleepy" => Some(State::Sleeping),
        _ => State::from_id(id).filter(|state| *state != State::Idle),
    }
}

impl Identity {
    /// Reads a saved mascot, whichever release saved it. A `botijo:` id takes
    /// exactly `<shape>/<eyes>/<finish>` and an optional `~<mood>`.
    pub fn from_id(id: &str) -> Option<Self> {
        let (body, mood) = id.split_once(MOOD).unwrap_or((id, ""));
        let identity = if let Some(spec) = body.strip_prefix(PREFIX) {
            let mut parts = spec.split('/');
            let identity = Self {
                shape: Shape::from_id(parts.next()?)?,
                eyes: Eyes::from_id(parts.next()?)?,
                finish: Finish::from_id(parts.next()?)?,
                mood: None,
            };
            parts.next().is_none().then_some(identity)?
        } else if let Some(shape) = body.strip_prefix("flat:") {
            find(&FLAT, shape)?
        } else if let Some(character) = body.strip_prefix("plush:") {
            find(&PLUSH, character)?
        } else {
            // The cast comes first: it shares some names with the flat ones.
            [&CAST[..], &SPRITES, &PLUSH, &FLAT]
                .into_iter()
                .find_map(|entries| find(entries, body))?
        };
        Some(Self {
            mood: mood_of(mood),
            ..identity
        })
    }

    /// The one a name gets, always the same.
    pub fn from_name(name: &str) -> Self {
        let Traits { shape, eyes, .. } = traits_of(name);
        Self {
            shape,
            eyes,
            finish: Finish::Gloss,
            mood: None,
        }
    }

    /// The text it is saved as.
    pub fn id(&self) -> String {
        let body = Self {
            mood: None,
            ..*self
        };
        let mut id = CAST
            .iter()
            .find(|(_, identity)| *identity == body)
            .map_or_else(
                || {
                    format!(
                        "{PREFIX}{}/{}/{}",
                        self.shape.id(),
                        self.eyes.id(),
                        self.finish.id()
                    )
                },
                |(name, _)| (*name).to_owned(),
            );
        if let Some(mood) = self.mood {
            id.push(MOOD);
            id += mood.id();
        }
        id
    }

    /// Everything that makes it unlike the rest, painted with a colour.
    pub fn traits(&self, color: u32) -> Traits {
        let own = |key: &str| {
            let text = format!("{key}\0{}/{}", self.shape.id(), self.eyes.id());
            f64::from(hash(&text)) / 4_294_967_296.
        };
        Traits {
            shape: self.shape,
            color,
            eyes: self.eyes,
            gap: 0.94 + own("gap") * 0.14,
            side: own("side") * 2. - 1.,
            phase: own("phase"),
        }
    }
}
