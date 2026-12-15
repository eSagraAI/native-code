//! SVG de avatares de bot generados por scripts/bot-avatars/generate.mjs.
//! No editar a mano.

pub(super) const STATES: [&str; 6] = ["idle", "thinking", "working", "waiting", "blocked", "done"];
pub(super) const AVATARS: [&str; 10] = [
    "book", "brain", "bunny", "cat", "cloud", "egg", "ghost", "rocket", "shield", "star",
];

pub(super) struct AvatarLayers {
    pub path: &'static str,
    pub body: &'static [u8],
    pub ribbons: Option<(&'static str, &'static [u8])>,
    pub eyes: Option<(&'static str, &'static [u8])>,
}

static LAYERS: [[AvatarLayers; 6]; 10] = [
    [
        AvatarLayers {
            path: "bots/book/idle.body.svg",
            body: include_bytes!("../../assets/bots/book/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/book/idle.eyes.svg",
                include_bytes!("../../assets/bots/book/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/book/thinking.body.svg",
            body: include_bytes!("../../assets/bots/book/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/book/working.body.svg",
            body: include_bytes!("../../assets/bots/book/working.body.svg"),
            ribbons: Some((
                "bots/book/working.ribbons.svg",
                include_bytes!("../../assets/bots/book/working.ribbons.svg"),
            )),
            eyes: Some((
                "bots/book/working.eyes.svg",
                include_bytes!("../../assets/bots/book/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/book/waiting.body.svg",
            body: include_bytes!("../../assets/bots/book/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/book/waiting.eyes.svg",
                include_bytes!("../../assets/bots/book/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/book/blocked.body.svg",
            body: include_bytes!("../../assets/bots/book/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/book/done.body.svg",
            body: include_bytes!("../../assets/bots/book/done.body.svg"),
            ribbons: Some((
                "bots/book/done.ribbons.svg",
                include_bytes!("../../assets/bots/book/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/book/done.eyes.svg",
                include_bytes!("../../assets/bots/book/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/brain/idle.body.svg",
            body: include_bytes!("../../assets/bots/brain/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/brain/idle.eyes.svg",
                include_bytes!("../../assets/bots/brain/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/brain/thinking.body.svg",
            body: include_bytes!("../../assets/bots/brain/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/brain/working.body.svg",
            body: include_bytes!("../../assets/bots/brain/working.body.svg"),
            ribbons: Some((
                "bots/brain/working.ribbons.svg",
                include_bytes!("../../assets/bots/brain/working.ribbons.svg"),
            )),
            eyes: Some((
                "bots/brain/working.eyes.svg",
                include_bytes!("../../assets/bots/brain/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/brain/waiting.body.svg",
            body: include_bytes!("../../assets/bots/brain/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/brain/waiting.eyes.svg",
                include_bytes!("../../assets/bots/brain/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/brain/blocked.body.svg",
            body: include_bytes!("../../assets/bots/brain/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/brain/done.body.svg",
            body: include_bytes!("../../assets/bots/brain/done.body.svg"),
            ribbons: Some((
                "bots/brain/done.ribbons.svg",
                include_bytes!("../../assets/bots/brain/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/brain/done.eyes.svg",
                include_bytes!("../../assets/bots/brain/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/bunny/idle.body.svg",
            body: include_bytes!("../../assets/bots/bunny/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/bunny/idle.eyes.svg",
                include_bytes!("../../assets/bots/bunny/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/bunny/thinking.body.svg",
            body: include_bytes!("../../assets/bots/bunny/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/bunny/working.body.svg",
            body: include_bytes!("../../assets/bots/bunny/working.body.svg"),
            ribbons: Some((
                "bots/bunny/working.ribbons.svg",
                include_bytes!("../../assets/bots/bunny/working.ribbons.svg"),
            )),
            eyes: Some((
                "bots/bunny/working.eyes.svg",
                include_bytes!("../../assets/bots/bunny/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/bunny/waiting.body.svg",
            body: include_bytes!("../../assets/bots/bunny/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/bunny/waiting.eyes.svg",
                include_bytes!("../../assets/bots/bunny/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/bunny/blocked.body.svg",
            body: include_bytes!("../../assets/bots/bunny/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/bunny/done.body.svg",
            body: include_bytes!("../../assets/bots/bunny/done.body.svg"),
            ribbons: Some((
                "bots/bunny/done.ribbons.svg",
                include_bytes!("../../assets/bots/bunny/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/bunny/done.eyes.svg",
                include_bytes!("../../assets/bots/bunny/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/cat/idle.body.svg",
            body: include_bytes!("../../assets/bots/cat/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/cat/idle.eyes.svg",
                include_bytes!("../../assets/bots/cat/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/cat/thinking.body.svg",
            body: include_bytes!("../../assets/bots/cat/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/cat/working.body.svg",
            body: include_bytes!("../../assets/bots/cat/working.body.svg"),
            ribbons: Some((
                "bots/cat/working.ribbons.svg",
                include_bytes!("../../assets/bots/cat/working.ribbons.svg"),
            )),
            eyes: Some((
                "bots/cat/working.eyes.svg",
                include_bytes!("../../assets/bots/cat/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/cat/waiting.body.svg",
            body: include_bytes!("../../assets/bots/cat/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/cat/waiting.eyes.svg",
                include_bytes!("../../assets/bots/cat/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/cat/blocked.body.svg",
            body: include_bytes!("../../assets/bots/cat/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/cat/done.body.svg",
            body: include_bytes!("../../assets/bots/cat/done.body.svg"),
            ribbons: Some((
                "bots/cat/done.ribbons.svg",
                include_bytes!("../../assets/bots/cat/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/cat/done.eyes.svg",
                include_bytes!("../../assets/bots/cat/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/cloud/idle.body.svg",
            body: include_bytes!("../../assets/bots/cloud/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/cloud/idle.eyes.svg",
                include_bytes!("../../assets/bots/cloud/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/cloud/thinking.body.svg",
            body: include_bytes!("../../assets/bots/cloud/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/cloud/working.body.svg",
            body: include_bytes!("../../assets/bots/cloud/working.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/cloud/working.eyes.svg",
                include_bytes!("../../assets/bots/cloud/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/cloud/waiting.body.svg",
            body: include_bytes!("../../assets/bots/cloud/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/cloud/waiting.eyes.svg",
                include_bytes!("../../assets/bots/cloud/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/cloud/blocked.body.svg",
            body: include_bytes!("../../assets/bots/cloud/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/cloud/done.body.svg",
            body: include_bytes!("../../assets/bots/cloud/done.body.svg"),
            ribbons: Some((
                "bots/cloud/done.ribbons.svg",
                include_bytes!("../../assets/bots/cloud/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/cloud/done.eyes.svg",
                include_bytes!("../../assets/bots/cloud/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/egg/idle.body.svg",
            body: include_bytes!("../../assets/bots/egg/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/egg/idle.eyes.svg",
                include_bytes!("../../assets/bots/egg/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/egg/thinking.body.svg",
            body: include_bytes!("../../assets/bots/egg/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/egg/working.body.svg",
            body: include_bytes!("../../assets/bots/egg/working.body.svg"),
            ribbons: Some((
                "bots/egg/working.ribbons.svg",
                include_bytes!("../../assets/bots/egg/working.ribbons.svg"),
            )),
            eyes: Some((
                "bots/egg/working.eyes.svg",
                include_bytes!("../../assets/bots/egg/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/egg/waiting.body.svg",
            body: include_bytes!("../../assets/bots/egg/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/egg/waiting.eyes.svg",
                include_bytes!("../../assets/bots/egg/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/egg/blocked.body.svg",
            body: include_bytes!("../../assets/bots/egg/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/egg/done.body.svg",
            body: include_bytes!("../../assets/bots/egg/done.body.svg"),
            ribbons: Some((
                "bots/egg/done.ribbons.svg",
                include_bytes!("../../assets/bots/egg/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/egg/done.eyes.svg",
                include_bytes!("../../assets/bots/egg/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/ghost/idle.body.svg",
            body: include_bytes!("../../assets/bots/ghost/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/ghost/idle.eyes.svg",
                include_bytes!("../../assets/bots/ghost/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/ghost/thinking.body.svg",
            body: include_bytes!("../../assets/bots/ghost/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/ghost/working.body.svg",
            body: include_bytes!("../../assets/bots/ghost/working.body.svg"),
            ribbons: Some((
                "bots/ghost/working.ribbons.svg",
                include_bytes!("../../assets/bots/ghost/working.ribbons.svg"),
            )),
            eyes: Some((
                "bots/ghost/working.eyes.svg",
                include_bytes!("../../assets/bots/ghost/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/ghost/waiting.body.svg",
            body: include_bytes!("../../assets/bots/ghost/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/ghost/waiting.eyes.svg",
                include_bytes!("../../assets/bots/ghost/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/ghost/blocked.body.svg",
            body: include_bytes!("../../assets/bots/ghost/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/ghost/done.body.svg",
            body: include_bytes!("../../assets/bots/ghost/done.body.svg"),
            ribbons: Some((
                "bots/ghost/done.ribbons.svg",
                include_bytes!("../../assets/bots/ghost/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/ghost/done.eyes.svg",
                include_bytes!("../../assets/bots/ghost/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/rocket/idle.body.svg",
            body: include_bytes!("../../assets/bots/rocket/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/rocket/idle.eyes.svg",
                include_bytes!("../../assets/bots/rocket/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/rocket/thinking.body.svg",
            body: include_bytes!("../../assets/bots/rocket/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/rocket/working.body.svg",
            body: include_bytes!("../../assets/bots/rocket/working.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/rocket/working.eyes.svg",
                include_bytes!("../../assets/bots/rocket/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/rocket/waiting.body.svg",
            body: include_bytes!("../../assets/bots/rocket/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/rocket/waiting.eyes.svg",
                include_bytes!("../../assets/bots/rocket/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/rocket/blocked.body.svg",
            body: include_bytes!("../../assets/bots/rocket/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/rocket/done.body.svg",
            body: include_bytes!("../../assets/bots/rocket/done.body.svg"),
            ribbons: Some((
                "bots/rocket/done.ribbons.svg",
                include_bytes!("../../assets/bots/rocket/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/rocket/done.eyes.svg",
                include_bytes!("../../assets/bots/rocket/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/shield/idle.body.svg",
            body: include_bytes!("../../assets/bots/shield/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/shield/idle.eyes.svg",
                include_bytes!("../../assets/bots/shield/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/shield/thinking.body.svg",
            body: include_bytes!("../../assets/bots/shield/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/shield/working.body.svg",
            body: include_bytes!("../../assets/bots/shield/working.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/shield/working.eyes.svg",
                include_bytes!("../../assets/bots/shield/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/shield/waiting.body.svg",
            body: include_bytes!("../../assets/bots/shield/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/shield/waiting.eyes.svg",
                include_bytes!("../../assets/bots/shield/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/shield/blocked.body.svg",
            body: include_bytes!("../../assets/bots/shield/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/shield/done.body.svg",
            body: include_bytes!("../../assets/bots/shield/done.body.svg"),
            ribbons: Some((
                "bots/shield/done.ribbons.svg",
                include_bytes!("../../assets/bots/shield/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/shield/done.eyes.svg",
                include_bytes!("../../assets/bots/shield/done.eyes.svg"),
            )),
        },
    ],
    [
        AvatarLayers {
            path: "bots/star/idle.body.svg",
            body: include_bytes!("../../assets/bots/star/idle.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/star/idle.eyes.svg",
                include_bytes!("../../assets/bots/star/idle.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/star/thinking.body.svg",
            body: include_bytes!("../../assets/bots/star/thinking.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/star/working.body.svg",
            body: include_bytes!("../../assets/bots/star/working.body.svg"),
            ribbons: Some((
                "bots/star/working.ribbons.svg",
                include_bytes!("../../assets/bots/star/working.ribbons.svg"),
            )),
            eyes: Some((
                "bots/star/working.eyes.svg",
                include_bytes!("../../assets/bots/star/working.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/star/waiting.body.svg",
            body: include_bytes!("../../assets/bots/star/waiting.body.svg"),
            ribbons: None,
            eyes: Some((
                "bots/star/waiting.eyes.svg",
                include_bytes!("../../assets/bots/star/waiting.eyes.svg"),
            )),
        },
        AvatarLayers {
            path: "bots/star/blocked.body.svg",
            body: include_bytes!("../../assets/bots/star/blocked.body.svg"),
            ribbons: None,
            eyes: None,
        },
        AvatarLayers {
            path: "bots/star/done.body.svg",
            body: include_bytes!("../../assets/bots/star/done.body.svg"),
            ribbons: Some((
                "bots/star/done.ribbons.svg",
                include_bytes!("../../assets/bots/star/done.ribbons.svg"),
            )),
            eyes: Some((
                "bots/star/done.eyes.svg",
                include_bytes!("../../assets/bots/star/done.eyes.svg"),
            )),
        },
    ],
];

pub(super) fn layers(name: &str, state: &str) -> &'static AvatarLayers {
    let avatar = AVATARS.iter().position(|id| *id == name).unwrap_or(0);
    let state = STATES.iter().position(|id| *id == state).unwrap_or(0);
    &LAYERS[avatar][state]
}
