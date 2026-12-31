//! Draws a moment of a Botijo as SVG, one layer over another.
use super::{
    badge::{badge_opacity, Badge, Pin},
    body::{Body, Dent},
    color::coated,
    eyes::{face_of, Face, Gaze, Glyph},
    fabric::{self, Cloth, Cut, Knit, LARGER, TUFT, WISP},
    finish::{Finish, Tones},
    geometry::{blob, lerp, number, round, Point},
    markup::{hex, translate, Tag},
    pose::Pose,
    shapes::{Mold, DIRECTIONS, RAYS},
};
use std::f64::consts::{PI, TAU};

/// How far around its canvas a Botijo can jump, lean or grow hair.
pub const MARGIN: f64 = 16.;
const OUTLINE: f64 = 5.;

/// Everything a drawing is made from. It owns its data, so it can be drawn
/// away from the thread that moves it.
#[derive(Clone, Debug)]
pub struct Shot {
    pub(super) mold: Mold,
    pub(super) gap: f64,
    pub(super) finish: Finish,
    pub(super) tones: Tones,
    pub(super) badge: Option<Badge>,
    /// Too small for blurs and fine hair.
    pub(super) small: bool,
    /// A glass body takes the eyes of whatever is behind it.
    pub(super) glass_ink: u32,
    pub(super) glyph: Option<Glyph>,
    pub(super) pose: Pose,
    pub(super) gaze: Gaze,
    /// Seconds it has been alive.
    pub(super) time: f64,
    pub(super) dent: Dent,
    /// How far a sweep of light has crossed the body, from 0 to 1.
    pub(super) gleam: f64,
    /// How far loose hair trails behind the body.
    pub(super) lag: Point,
}

impl Shot {
    /// A document with room for the jumps, `MARGIN` around the canvas.
    pub fn svg(&self) -> String {
        let side = 100. + MARGIN * 2.;
        self.document([-MARGIN, -MARGIN, side, side])
    }

    /// A document cut to the canvas, for a picture that never moves.
    pub fn portrait(&self) -> String {
        self.document([0., 0., 100., 100.])
    }

    fn document(&self, view: [f64; 4]) -> String {
        Tag::new("svg")
            .set("xmlns", "http://www.w3.org/2000/svg")
            .set("viewBox", view.map(number).join(" "))
            .wrap(self.scene())
    }

    pub(super) fn body(&self) -> Body {
        Body::new(&self.mold, &self.pose, self.time, self.dent)
    }

    pub(super) fn face(&self, body: &Body) -> Face {
        face_of(
            &self.mold, self.gap, self.small, body, &self.pose, &self.gaze, self.glyph,
        )
    }

    fn scene(&self) -> String {
        let body = self.body();
        let face = self.face(&body);
        let cloth = match self.finish {
            Finish::Plush => Some(Cloth::Fur),
            Finish::Crochet => Some(Cloth::Yarn),
            Finish::Fuzz => Some(Cloth::Fluff),
            _ => None,
        };
        let (defs, mut skin) = match cloth {
            Some(cloth) => self.fabric(cloth, &body),
            None => self.smooth(&body),
        };
        let mut sign = String::new();
        if let Some(badge) = self.badge {
            let pin = Pin::new(badge, self.finish);
            let [x, y] = pin.place(&body.outline, &face.eyes);
            let place = translate(x, y);
            let opacity = badge_opacity(self.pose.puff);
            if pin.gap > 0. {
                skin = Tag::new("g").set("mask", "url(#b-gap)").wrap(skin);
            }
            sign = Tag::new("g")
                .set("transform", &place)
                .num("opacity", opacity)
                .wrap(self.sign(&pin, &place, opacity));
        }
        let content = skin + &self.eyes(&face) + &sign;
        Tag::new("defs").wrap(defs)
            + &Tag::new("g")
                .set(
                    "transform",
                    translate(self.pose.x, self.pose.y + self.pose.float),
                )
                .wrap(content)
    }

    fn paint(&self, lit: u32, base: u32, deep: u32) -> String {
        let [a, b, c] = self.finish.recipe().body;
        Tag::new("radialGradient")
            .set("id", "b-b")
            .set("gradientUnits", "userSpaceOnUse")
            .num("cx", 34.)
            .num("cy", 24.)
            .num("r", 72.)
            .wrap(stop(0., a, lit) + &stop(0.5, b, base) + &stop(1., c, deep))
    }

    /// The light and the shadow that make a body look round.
    fn shade(&self) -> String {
        let Tones { rim, dark, .. } = self.tones;
        along("b-r").wrap(
            stop(0., 0.85, rim)
                + &stop(0.36, 0., rim)
                + &stop(0.42, 0., dark)
                + &stop(0.9, 1., dark),
        )
    }

    fn glow(&self) -> f64 {
        round(self.pose.glow.clamp(0., 1.))
    }

    fn glow_paint(&self) -> String {
        if self.glow() == 0. {
            return String::new();
        }
        let rim = self.tones.rim;
        Tag::new("radialGradient")
            .set("id", "b-l")
            .set("gradientUnits", "userSpaceOnUse")
            .num("cx", 50.)
            .num("cy", 52.)
            .num("r", 46.)
            .wrap(stop(0., 0.9, rim) + &stop(1., 0., rim))
    }

    fn smooth(&self, body: &Body) -> (String, String) {
        let recipe = self.finish.recipe();
        let tones = self.tones;
        let edge = blob(&body.outline, "Z");
        let mut defs = self.paint(tones.lit, tones.base, tones.deep);
        if recipe.rim == 0. {
            let path = Tag::new("path").set("d", edge);
            let skin = if self.finish == Finish::Line {
                path.set("fill", "none")
                    .set("stroke", "url(#b-b)")
                    .num("stroke-width", OUTLINE)
            } else {
                path.set("fill", "url(#b-b)")
            };
            return (defs, skin.end());
        }
        defs += &self.shade();
        defs += &along("b-e").wrap(
            stop(0., 1., tones.rim)
                + &stop(0.33, 0., tones.rim)
                + &stop(0.5, 0., tones.glow)
                + &stop(0.9, 1., tones.glow),
        );
        defs += &self.glow_paint();
        defs += &Tag::new("clipPath")
            .set("id", "b-c")
            .wrap(Tag::new("path").set("id", "b-p").set("d", edge).end());
        if !self.small {
            defs += &blur("b-f", 4.4, 10, 10);
            defs += &blur("b-h", 1.5, 4, 4);
        }
        let outline = || Tag::new("use").set("href", "#b-p");
        let mut volume = String::new();
        if self.glow() > 0. {
            volume += &Tag::new("circle")
                .num("cx", 50.)
                .num("cy", 50.)
                .num("r", 50.)
                .set("fill", "url(#b-l)")
                .num("fill-opacity", self.glow())
                .end();
        }
        volume += &outline()
            .set("stroke", "url(#b-r)")
            .num("stroke-width", if self.small { 11. } else { 17. })
            .num(
                "stroke-opacity",
                recipe.rim * if self.small { 0.6 } else { 1. },
            )
            .maybe(!self.small, "filter", "url(#b-f)")
            .end();
        volume += &outline()
            .set("stroke", "url(#b-e)")
            .num("stroke-width", 5.)
            .num(
                "stroke-opacity",
                recipe.edge * if self.small { 0.7 } else { 1. },
            )
            .maybe(!self.small, "filter", "url(#b-h)")
            .end();
        let gleams = recipe.polish > 0. && self.gleam > 0. && self.gleam < 1.;
        if gleams {
            defs += &Tag::new("linearGradient")
                .set("id", "b-g")
                .set("gradientUnits", "userSpaceOnUse")
                .num("x1", -53.8)
                .num("y1", 45.)
                .num("x2", -21.8)
                .num("y2", 53.)
                .wrap(stop(0., 0., 0xffffff) + &stop(0.5, 1., 0xffffff) + &stop(1., 0., 0xffffff));
            volume += &Tag::new("path")
                .set("d", "M-40 -10H-6L-36 110H-70Z")
                .set("fill", "url(#b-g)")
                .set("transform", translate(self.gleam * 184., 0.))
                .num("fill-opacity", 0.55)
                .end();
        }
        let mut skin = outline().set("fill", "url(#b-b)").end()
            + &Tag::new("g")
                .set("clip-path", "url(#b-c)")
                .set("fill", "none")
                .wrap(volume);
        if recipe.polish > 0. {
            defs += &Tag::new("linearGradient")
                .set("id", "b-s")
                .num("x1", 0.2)
                .num("y1", -0.2)
                .num("x2", 0.8)
                .num("y2", 1.25)
                .wrap(stop(0., 1., 0xffffff) + &stop(1., 0.12, 0xffffff));
            let soft = soften(body);
            let [x, y] = spot_of(&soft, body.middle, body.turn);
            let room = self.mold.room * self.pose.puff;
            skin += &Tag::new("path")
                .set("fill", "url(#b-s)")
                .num("fill-opacity", recipe.polish)
                .set("d", blob(&streak_of(&soft, body.middle, body.turn), "Z"))
                .end();
            skin += &Tag::new("circle")
                .set("fill", "#fff")
                .num("fill-opacity", recipe.polish * 0.7)
                .num("cx", round(x))
                .num("cy", round(y))
                .num("r", round(((room - 12.) / 5.).clamp(0., 2.)))
                .end();
        }
        (defs, skin)
    }

    /// The dye, the texture and on top of it what makes the body look round.
    fn fabric(&self, cloth: Cloth, body: &Body) -> (String, String) {
        let small = self.small;
        let Tones {
            lit,
            base,
            deep,
            dark,
            rim,
            ..
        } = self.tones;
        let cut = Cut::new(cloth, &self.mold, body, &self.pose);
        let cloth_rect = || cut.sized(Tag::new("rect")).end();
        let path = Tag::new("path").set("id", "b-p").set("d", &cut.skin).end();
        let outline = || Tag::new("use").set("href", "#b-p");
        let knit = (cloth == Cloth::Yarn).then(|| Knit::new(&self.mold, &self.pose, small));
        let mut defs = if cloth == Cloth::Fur {
            // The skin is darker than the hair that grows on it.
            let [lit, base, deep] = [lit, base, deep].map(|tone| coated(tone, dark, 0.25));
            self.paint(lit, base, deep)
        } else {
            self.paint(lit, base, deep)
        };
        defs += &self.shade();
        defs += &self.glow_paint();
        let wearing = |tag: Tag, id: &str| {
            tag.set("marker-mid", format!("url(#{id})"))
                .set("marker-end", format!("url(#{id})"))
        };
        match (&knit, cloth) {
            (Some(knit), _) => {
                defs += &Tag::new("clipPath").set("id", "b-c").wrap(path);
                defs += &knit.paints(small, |tag| cut.sized(tag), &cut.pelt);
            }
            (None, cloth) => {
                let fluffy = cloth == Cloth::Fluff;
                let hair = Tag::new("path").set("id", "b-h");
                if fluffy {
                    defs += &tuft(
                        "b-k",
                        fluff_stroke(Tag::new("path").set("d", fabric::fluff(small)), small),
                    );
                    defs += &hair
                        .set("d", fabric::patch(small))
                        .set("fill", "none")
                        .end();
                    if !small {
                        defs += &felt_paint(dark, rim);
                    }
                } else {
                    // The same hair, long enough to be seen on a small one.
                    defs += &tuft(
                        "b-k",
                        Tag::new("path")
                            .set("d", TUFT)
                            .maybe(small, "transform", format!("scale({LARGER})"))
                            .maybe(small, "fill-opacity", "0.75"),
                    );
                    if !small {
                        let wisp = Tag::new("path").set("d", WISP).num("fill-opacity", 0.5);
                        defs += &tuft("b-w", wisp);
                    }
                    defs += &hair.set("d", fabric::coat(small)).end();
                }
                let mut shown = path;
                if fluffy {
                    // The edge fades away among the fluff that grows on it.
                    for (width, opacity) in [(0.8, 0.5), (1.6, 0.35), (2.6, 0.2)] {
                        shown += &outline()
                            .set("fill", "none")
                            .set("stroke", "#fff")
                            .num("stroke-width", width)
                            .num("stroke-opacity", opacity)
                            .set("marker-mid", "none")
                            .set("marker-end", "none")
                            .end();
                    }
                } else if !small {
                    shown += &wearing(Tag::new("g").num("fill-opacity", 0.), "b-w")
                        .set("transform", translate(self.lag[0], self.lag[1]))
                        .wrap(outline().end());
                }
                let mask = Tag::new("mask")
                    .set("id", "b-c")
                    .set("maskUnits", "userSpaceOnUse")
                    .set("mask-type", "alpha")
                    .set("fill", "#fff");
                defs += &cut.sized(wearing(mask, "b-k")).wrap(shown);
            }
        }
        if !small {
            defs += &blur("b-f", 1.1, 20, 100);
        }

        let mut skin = match cloth {
            Cloth::Yarn => {
                Tag::new("g").set("fill", hex(dark)).wrap(cloth_rect())
                    + &Tag::new("g")
                        .set("fill", "url(#b-b)")
                        .set("mask", "url(#b-q)")
                        .wrap(cloth_rect())
                    + &Tag::new("g").set("transform", &cut.pelt).wrap(if small {
                        String::new()
                    } else {
                        fabric::threads(dark, rim)
                    })
            }
            _ => Tag::new("g").set("fill", "url(#b-b)").wrap(cloth_rect()),
        };
        if cloth != Cloth::Yarn {
            let fluffy = cloth == Cloth::Fluff;
            if fluffy && !small {
                skin += &Tag::new("g").set("transform", &cut.felt).wrap(
                    Tag::new("rect")
                        .num("x", -68.)
                        .num("y", -68.)
                        .num("width", 136.)
                        .num("height", 136.)
                        .set("fill", "url(#b-v)")
                        .end(),
                );
            }
            let layers = if fluffy {
                fabric::patches(small)
            } else {
                fabric::hair(small)
            };
            let coat: String = layers
                .iter()
                .zip(&cut.coats)
                .map(|(hair, place)| Tag::new("g").set("transform", place).wrap(hair))
                .collect();
            let shine = Tag::new("g");
            let shine = match (fluffy, small) {
                (true, true) => shine.num("stroke-width", 4.6).num("stroke-opacity", 0.4),
                (true, false) => shine.num("stroke-width", 1.9).num("stroke-opacity", 0.6),
                _ => shine.num("stroke-opacity", 0.4),
            };
            skin += &Tag::new("g").set("transform", &cut.pelt).wrap(
                shine
                    .set("stroke", hex(if fluffy { rim } else { lit }))
                    .wrap(coat),
            );
        }
        if self.glow() > 0. {
            skin += &Tag::new("g")
                .set("fill", "url(#b-l)")
                .num("fill-opacity", self.glow())
                .wrap(cloth_rect());
        }
        skin += &self.folds(cloth);
        let skin = Tag::new("g")
            .set(
                if cloth == Cloth::Yarn {
                    "clip-path"
                } else {
                    "mask"
                },
                "url(#b-c)",
            )
            .set("fill", "none")
            .wrap(skin);
        (defs, skin)
    }

    /// Strokes that add up to a soft shadow, without the cost of a blur.
    fn folds(&self, cloth: Cloth) -> String {
        let fluffy = cloth == Cloth::Fluff;
        let widths: &[f64] = match (self.small, fluffy) {
            (true, _) => &[24., 9.],
            (false, true) => &[29., 20., 11.],
            (false, false) => &[27., 18., 10., 4.],
        };
        let stroke = |width: f64| {
            Tag::new("use")
                .set("href", "#b-p")
                .num("stroke-width", width)
        };
        let opacity = match (self.small, fluffy) {
            (true, _) => 0.4,
            (false, true) => 0.15,
            (false, false) => 0.23,
        };
        let shade = Tag::new("g")
            .set("stroke", "url(#b-r)")
            .num("stroke-opacity", opacity)
            .wrap(
                widths
                    .iter()
                    .map(|width| stroke(*width).end())
                    .collect::<String>(),
            );
        if !fluffy {
            return shade;
        }
        let halo = stroke(10.).num("stroke-opacity", 0.05).end()
            + &stroke(4.5).num("stroke-opacity", 0.08).end();
        shade + &Tag::new("g").set("stroke", hex(self.tones.rim)).wrap(halo)
    }

    fn eyes(&self, face: &Face) -> String {
        let recipe = self.finish.recipe();
        let fabric = self.finish.is_fabric();
        let ink = hex(match self.finish {
            Finish::Line => self.tones.base,
            Finish::Glass => self.glass_ink,
            _ => self.tones.ink,
        });
        let mut eyes: String = face
            .eyes
            .iter()
            .filter(|eye| !eye.is_empty())
            .map(|eye| {
                Tag::new("path")
                    .set("d", blob(eye, "Z"))
                    .set("fill", &ink)
                    .end()
            })
            .collect();
        if fabric {
            // Where the eyes sink into a fabric, it gets darker around them.
            let dark = hex(self.tones.dark);
            let hollow = Tag::new("g")
                .num("fill-opacity", 0.)
                .num("stroke-width", if self.small { 2. } else { 3.6 })
                .num("opacity", if self.small { 0.2 } else { 0.45 })
                .maybe(!self.small, "filter", "url(#b-f)")
                .set("fill", &dark)
                .set("stroke", &dark)
                .wrap(Tag::new("use").set("href", "#b-y").end());
            eyes = hollow + &Tag::new("g").set("id", "b-y").wrap(eyes);
        }
        if fabric || recipe.polish > 0. {
            let sparks: String = face
                .glints
                .iter()
                .map(|glint| {
                    let [rx, ry] = glint.radii.map(round);
                    format!(
                        "M{} {}a{rx} {ry} 0 1 0 {} 0a{rx} {ry} 0 1 0 {} 0",
                        number(round(glint.center[0] - glint.radii[0])),
                        number(round(glint.center[1])),
                        number(round(rx * 2.)),
                        number(round(rx * -2.))
                    )
                })
                .collect();
            if !sparks.is_empty() {
                eyes += &Tag::new("path")
                    .set("fill", "#fff")
                    .num("fill-opacity", 0.95)
                    .set("d", sparks)
                    .end();
            }
        }
        eyes
    }

    fn sign(&self, pin: &Pin, place: &str, opacity: f64) -> String {
        let small = self.small;
        let Tones {
            lit,
            base,
            deep,
            dark,
            rim,
            ..
        } = pin.colors;
        // One path lets the sign and its detached dot share a gradient.
        let mut cut = blob(&pin.outline, "Z");
        if let Some([x, y, r]) = pin.dot {
            cut += &format!(
                "M{} {y}a{r} {r} 0 1 0 {} 0a{r} {r} 0 1 0 {} 0Z",
                number(round(x - r)),
                2. * r,
                -2. * r
            );
        }
        let path = Tag::new("path").set("id", "b-pin").set("d", cut).end();
        let shape = || Tag::new("use").set("href", "#b-pin");
        let color = hex(pin.color);
        if pin.gap > 0. {
            let ground = Tag::new("rect")
                .num("x", -100.)
                .num("y", -100.)
                .num("width", 300.)
                .num("height", 300.)
                .set("fill", "#fff")
                .end();
            let hole = shape()
                .set("fill", "#000")
                .set("stroke", "#000")
                .num("stroke-width", pin.border + 2. * pin.gap)
                .set("transform", place)
                .num("opacity", opacity)
                .end();
            let path = path + &Tag::new("mask").set("id", "b-gap").wrap(ground + &hole);
            let sign = if pin.border > 0. {
                shape()
                    .set("fill", "none")
                    .set("stroke", color)
                    .num("stroke-width", pin.border)
            } else {
                shape().set("fill", color)
            };
            return Tag::new("defs").wrap(path) + &sign.end();
        }
        let glass = self.finish == Finish::Glass;
        let fabric = self.finish.is_fabric();
        let polish = self.finish.recipe().polish;
        let mut defs = path
            + &Tag::new("radialGradient")
                .set("id", "b-tone")
                .num("cx", 0.25)
                .num("cy", 0.12)
                .num("r", 0.91)
                .wrap(
                    stop(0., 1., lit)
                        + &stop(0.47, 1., base)
                        + &stop(0.84, 1., deep)
                        + &stop(1., 1., dark),
                )
            + &Tag::new("clipPath").set("id", "b-edge").wrap(shape().end());
        if !small {
            defs += &Tag::new("filter")
                .set("id", "b-cast")
                .set("filterUnits", "userSpaceOnUse")
                .num("x", -24.)
                .num("y", -24.)
                .num("width", 48.)
                .num("height", 48.)
                .wrap(Tag::new("feGaussianBlur").num("stdDeviation", 1.05).end());
        }
        let shadow = shape()
            .set("fill", "#280f3b")
            .set("transform", "translate(-.6 1.55)")
            .num("opacity", if glass { 0.15 } else { 0.28 })
            .maybe(!small, "filter", "url(#b-cast)")
            .end();
        let hem = match self.finish {
            Finish::Fuzz => {
                let [x, y, radius] = pin.dot.unwrap_or_default();
                let spot =
                    DIRECTIONS.map(|[across, down]| [x + across * radius, y + down * radius]);
                Tag::new("path")
                    .set(
                        "d",
                        fabric::hem(&pin.outline, small) + &fabric::hem(&spot, small),
                    )
                    .set("transform", "scale(.1)")
                    .set("fill", "none")
                    .set("stroke", "url(#b-tone)")
                    .set("stroke-linecap", "round")
                    .num("stroke-width", if small { 3.2 } else { 2. })
                    .num("stroke-opacity", 0.8)
                    .end()
            }
            Finish::Plush | Finish::Crochet => {
                let knit = self.finish == Finish::Crochet;
                shape()
                    .set("fill", "none")
                    .set("stroke", hex(base))
                    .set("stroke-linecap", "round")
                    .set(
                        "stroke-dasharray",
                        if knit {
                            ".64 1.25"
                        } else {
                            ".15 .53 .14 .12 .08 .5"
                        },
                    )
                    .num("stroke-width", if knit { 1.24 } else { 1.84 })
                    .num("opacity", 0.85)
                    .end()
            }
            _ => String::new(),
        };
        let paint = shape()
            .set("fill", "url(#b-tone)")
            .num("opacity", if glass { 0.68 } else { 1. })
            .end();
        let mut surface = match self.finish {
            Finish::Crochet => fabric::swatch(dark, rim),
            Finish::Fuzz => fabric::lint(small, dark, rim),
            Finish::Plush => Tag::new("g")
                .set("transform", "scale(.33)")
                .set("fill", "none")
                .set("stroke", hex(coated(lit, 0xffffff, 0.35)))
                .num("stroke-opacity", 0.48)
                .wrap(fabric::hair(small).concat()),
            _ => String::new(),
        };
        let lip = match self.finish {
            Finish::Glass => 0.87,
            Finish::Fuzz => 0.12,
            _ if fabric => 0.28,
            _ => 0.55,
        };
        surface += &shape()
            .set("transform", "translate(.42 .95)")
            .set("fill", "none")
            .set("stroke", hex(coated(rim, 0xffffff, 0.57)))
            .num("stroke-width", 1.5)
            .num("opacity", lip)
            .end();
        if polish > 0. {
            surface += &Tag::new("path")
                .set("d", pin.kind.glint())
                .set("fill", "none")
                .set("stroke", "#fff")
                .set("stroke-linejoin", "round")
                .set("stroke-linecap", "round")
                .num("stroke-width", 1.56)
                .num("opacity", polish * 0.88)
                .end();
        }
        Tag::new("defs").wrap(defs)
            + &shadow
            + &hem
            + &paint
            + &Tag::new("g").set("clip-path", "url(#b-edge)").wrap(surface)
    }
}

fn stop(offset: f64, opacity: f64, color: u32) -> String {
    Tag::new("stop")
        .num("offset", offset)
        .num("stop-opacity", opacity)
        .set("stop-color", hex(color))
        .end()
}

/// The way the light falls on every body.
fn along(id: &str) -> Tag {
    Tag::new("linearGradient")
        .set("id", id)
        .set("gradientUnits", "userSpaceOnUse")
        .num("x1", 24.)
        .num("y1", 12.)
        .num("x2", 76.)
        .num("y2", 102.)
}

fn blur(id: &str, amount: f64, aside: u32, above: u32) -> String {
    Tag::new("filter")
        .set("id", id)
        .set("x", format!("-{aside}%"))
        .set("y", format!("-{above}%"))
        .set("width", format!("{}%", 100 + aside * 2))
        .set("height", format!("{}%", 100 + above * 2))
        .set("color-interpolation-filters", "sRGB")
        .wrap(Tag::new("feGaussianBlur").num("stdDeviation", amount).end())
}

/// Markers are the shortest way to put a tuft on every point of an edge.
fn tuft(id: &str, hair: Tag) -> String {
    Tag::new("marker")
        .set("id", id)
        .set("orient", "auto")
        .set("markerUnits", "userSpaceOnUse")
        .set("overflow", "visible")
        .set("fill", "#fff")
        .wrap(hair.end())
}

fn fluff_stroke(tag: Tag, small: bool) -> Tag {
    tag.set("transform", "scale(0.1)")
        .set("fill", "none")
        .set("stroke", "#fff")
        .set("stroke-linecap", "round")
        .num("stroke-width", if small { 5. } else { 1.9 })
        .num("stroke-opacity", 0.75)
}

/// Dark fibres under others in the light, which leave no skin in sight. Only
/// a square of it is drawn, or so many would take far too long.
fn felt_paint(dark: u32, rim: u32) -> String {
    const TILE: f64 = 22.;
    let mut patches = String::new();
    for x in [-220., 0., 220.] {
        for y in [-220., 0., 220.] {
            patches += &Tag::new("use")
                .set("href", "#b-h")
                .num("x", x)
                .num("y", y)
                .end();
        }
    }
    let shade = Tag::new("g")
        .num("stroke-width", 5.5)
        .num("stroke-opacity", 0.15)
        .set("fill", hex(dark))
        .set("stroke", hex(dark))
        .wrap(
            Tag::new("g")
                .set("id", "b-u")
                .set("transform", "scale(0.1)")
                .wrap(patches),
        );
    // Turned, it still joins on all sides, but no fibre covers another.
    let shine = Tag::new("g")
        .num("stroke-width", 3.6)
        .num("stroke-opacity", 0.28)
        .set("stroke", hex(rim))
        .wrap(
            Tag::new("use")
                .set("href", "#b-u")
                .set("transform", "rotate(90)")
                .end(),
        );
    Tag::new("pattern")
        .set("id", "b-v")
        .set("patternUnits", "userSpaceOnUse")
        .num("x", TILE / -2.)
        .num("y", TILE / -2.)
        .num("width", TILE)
        .num("height", TILE)
        .wrap(shade + &shine)
}

// ---- Reflections ----------------------------------------------------------

fn between([x, y]: Point, [to_x, to_y]: Point, amount: f64) -> Point {
    [lerp(x, to_x, amount), lerp(y, to_y, amount)]
}

/// The same body without its bumps: the edge only moves away from the middle
/// little by little. Reflections follow this one, because on the real one
/// they would bend around every ear.
fn soften(body: &Body) -> [Point; RAYS] {
    let slope = (TAU / RAYS as f64 * 0.7).exp();
    let reaches = body
        .outline
        .map(|[x, y]| (x - body.middle[0]).hypot(y - body.middle[1]));
    let mut calm = reaches;
    for turn in [1, RAYS - 1] {
        for step in 0..RAYS * 2 {
            let ray = step * turn % RAYS;
            let next = (ray + turn) % RAYS;
            calm[next] = calm[next].min(calm[ray] * slope);
        }
    }
    std::array::from_fn(|ray| {
        let share = calm[ray] / reaches[ray];
        between(
            body.middle,
            body.outline[ray],
            if share.is_finite() { share } else { 0. },
        )
    })
}

/// A point of an edge, averaged with the ones around it.
fn edge_at(outline: &[Point; RAYS], turn: f64, angle: f64) -> Point {
    let ray = (angle - turn) / TAU * RAYS as f64;
    let first = ray.floor();
    let rest = ray - first;
    let mut sum = [0., 0.];
    let mut whole = 0.;
    for offset in [-6., -3., 0., 3., 6.] {
        let weight = (-(offset / 4.4_f64).powi(2)).exp();
        let index = (first + offset).rem_euclid(RAYS as f64) as usize;
        let [x, y] = between(outline[index], outline[(index + 1) % RAYS], rest);
        sum = [sum[0] + x * weight, sum[1] + y * weight];
        whole += weight;
    }
    sum.map(|value| value / whole)
}

/// Reflection that follows the edge of the body from the inside.
fn streak_of(outline: &[Point; RAYS], center: Point, turn: f64) -> Vec<Point> {
    const STEPS: usize = 9;
    const OUTER: f64 = 0.86;
    const INNER: f64 = 0.69;
    let middle = (OUTER + INNER) / 2.;
    let half = (OUTER - INNER) / 2.;
    let mut far = Vec::with_capacity(20);
    let mut near = Vec::with_capacity(10);
    for step in 0..=STEPS {
        let step = step as f64;
        let edge = edge_at(outline, turn, lerp(-2.74, -1.74, step / STEPS as f64));
        let bulge = (PI * (step + 0.35) / (STEPS as f64 + 0.7)).sin();
        let fat = half * bulge.sqrt();
        far.push(between(center, edge, middle + fat));
        near.push(between(center, edge, middle - fat));
    }
    near.reverse();
    far.extend(near);
    far
}

/// Small reflection right below the streak.
fn spot_of(outline: &[Point; RAYS], center: Point, turn: f64) -> Point {
    between(center, edge_at(outline, turn, -2.96), 0.79)
}
