//! The characters of the Bots: a port of
//! [Botijo](https://github.com/zamarrowski/botijo) 0.4.0, MIT © Sergio Zamarro
//! (see `docs/licenses/LICENSE-BOTIJO-MIT`).
//!
//! A mascot id says who a Bot is ([`Identity`]) and a [`State`] what it is up
//! to. A [`Puppet`] moves from one state to the next on springs, and a
//! [`Shot`] of it becomes an SVG document. Nothing here knows about windows,
//! clocks or threads: whoever paints it decides when to move it and where to
//! rasterise it.
mod badge;
mod body;
mod color;
mod eyes;
mod fabric;
mod finish;
mod geometry;
mod gestures;
mod identity;
mod life;
mod markup;
mod pose;
mod puppet;
mod scene;
mod shapes;
mod states;
#[cfg(test)]
mod tests;
mod traits;

pub use badge::Badge;
pub use finish::Finish;
pub use gestures::Gesture;
pub use identity::{Identity, CAST};
pub use puppet::{attention_of, Look, Puppet};
pub use scene::{Shot, MARGIN};
pub use shapes::Shape;
pub use states::State;
pub use traits::{traits_of, Eyes, Traits, COLORS};
