//! Pinned TinyASR speech models (Apache-2.0). Downloads always come from the
//! exact Hugging Face revision below; every compressed file is verified with
//! its SHA-256, and the files we have measured also carry the uncompressed
//! digest so a corrupted install is caught before loading.

/// Hugging Face revision of `TelegramMessenger/TinyASR` used for every model
/// download. Bump this together with the digests below.
pub const MODEL_REPOSITORY: &str = "TelegramMessenger/TinyASR";
pub const MODEL_REVISION: &str = "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239";

/// Base URL for a model file inside the pinned revision.
pub fn model_url(gz_file: &str) -> String {
    format!("https://huggingface.co/{MODEL_REPOSITORY}/resolve/{MODEL_REVISION}/models/{gz_file}")
}

#[derive(Debug)]
pub struct PackDef {
    /// Pack id, also the `.tzf` file stem (`en-es-it-pt`).
    pub id: &'static str,
    /// Language codes the pack covers (base codes; the model file carries its
    /// exact variant codes, which are resolved at load time).
    pub languages: &'static [&'static str],
    /// Human readable language list for Settings.
    pub label: &'static str,
    /// Compressed size in bytes (as listed by the repository).
    pub gz_size: u64,
    /// SHA-256 of the `.tzf.gz` download.
    pub gz_sha256: &'static str,
    /// SHA-256 of the uncompressed `.tzf` when measured.
    pub plain_sha256: Option<&'static str>,
}

impl PackDef {
    pub fn file(&self) -> String {
        format!("{}.tzf", self.id)
    }
    pub fn gz_file(&self) -> String {
        format!("{}.tzf.gz", self.id)
    }
    pub fn url(&self) -> String {
        model_url(&self.gz_file())
    }
}

#[derive(Debug)]
pub struct SharedDef {
    pub id: &'static str,
    /// File name on disk after decompression (`silero_vad.onnx`, ...).
    pub file: &'static str,
    pub label: &'static str,
    /// Why the shared file matters, for Settings.
    pub description: &'static str,
    pub gz_size: u64,
    pub gz_sha256: &'static str,
    pub plain_sha256: Option<&'static str>,
    /// Shared files every dictation download needs.
    pub required: bool,
}

impl SharedDef {
    pub fn gz_file(&self) -> String {
        format!("{}.gz", self.file)
    }
    pub fn url(&self) -> String {
        model_url(&self.gz_file())
    }
}

pub const SILERO_VAD: &str = "silero_vad.onnx";
pub const TINYLID: &str = "tinylid.bin";
pub const TINYPAR: &str = "tinypar.tpar";

pub const SHARED: &[SharedDef] = &[
    SharedDef {
        id: "silero",
        file: SILERO_VAD,
        label: "Voice activity detection",
        description: "Silero VAD (MIT): detects speech and silence for streaming and end-of-turn.",
        gz_size: 1_936_861,
        gz_sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
        plain_sha256: Some("f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31"),
        required: true,
    },
    SharedDef {
        id: "tinylid",
        file: TINYLID,
        label: "Language detection",
        description:
            "tinylid (Apache-2.0): picks the spoken language when dictation is set to Auto.",
        gz_size: 3_877_996,
        gz_sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
        plain_sha256: Some("fd4535843d26625a3267b5ca269e145007c62188da718672930bb409653e64bc"),
        required: true,
    },
    SharedDef {
        id: "tinypar",
        file: TINYPAR,
        label: "Paragraph formatting",
        description:
            "tinypar (Apache-2.0): paragraph and line-break formatting for long dictation.",
        gz_size: 714_826,
        gz_sha256: "cc84c450dd4e4fd84932e09f1e4154cced22ce2026a2e949d26ceeca072a4d50",
        plain_sha256: Some("0a1d94dd4580a67ba3a38946ff66681e2640bf02e411604410a12b6103896ac9"),
        required: false,
    },
];

pub const DEFAULT_PACK: &str = "en-es-it-pt";

pub const PACKS: &[PackDef] = &[
    PackDef {
        id: "en-es-it-pt",
        languages: &["en", "es", "it", "pt"],
        label: "English, Spanish, Italian, Portuguese",
        gz_size: 32_201_841,
        gz_sha256: "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
        plain_sha256: Some("93d31b5893148bc52012611ad0075fd84d1b51eee5b32bac8fca39fa1c8afdf3"),
    },
    PackDef {
        id: "en-fa",
        languages: &["en", "fa"],
        label: "English, Persian",
        gz_size: 30_111_631,
        gz_sha256: "026ec5da9f9eede7619f2c18e1fe2766a389dd6368f998572d2edc7cb9e36411",
        plain_sha256: None,
    },
    PackDef {
        id: "en-km",
        languages: &["en", "km"],
        label: "English, Khmer",
        gz_size: 30_127_841,
        gz_sha256: "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590",
        plain_sha256: None,
    },
    PackDef {
        id: "en-ru-uk",
        languages: &["en", "ru", "uk"],
        label: "English, Russian, Ukrainian",
        gz_size: 33_400_935,
        gz_sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
        plain_sha256: None,
    },
    PackDef {
        id: "fr-de",
        languages: &["fr", "de"],
        label: "French, German",
        gz_size: 32_274_593,
        gz_sha256: "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226",
        plain_sha256: None,
    },
    PackDef {
        id: "nl-sv-no-da-is-af",
        languages: &["nl", "sv", "no", "da", "is", "af"],
        label: "Dutch, Swedish, Norwegian, Danish, Icelandic, Afrikaans",
        gz_size: 38_278_216,
        gz_sha256: "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234",
        plain_sha256: None,
    },
    PackDef {
        id: "bg-sr-hr-bs-sl-mk",
        languages: &["bg", "sr", "hr", "bs", "sl", "mk"],
        label: "Bulgarian, Serbian, Croatian, Bosnian, Slovenian, Macedonian",
        gz_size: 36_792_910,
        gz_sha256: "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189",
        plain_sha256: None,
    },
    PackDef {
        id: "pl-cs-sk",
        languages: &["pl", "cs", "sk"],
        label: "Polish, Czech, Slovak",
        gz_size: 31_813_763,
        gz_sha256: "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd",
        plain_sha256: None,
    },
    PackDef {
        id: "hu-fi-et",
        languages: &["hu", "fi", "et"],
        label: "Hungarian, Finnish, Estonian",
        gz_size: 37_774_766,
        gz_sha256: "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353",
        plain_sha256: None,
    },
    PackDef {
        id: "ro-sq",
        languages: &["ro", "sq"],
        label: "Romanian, Albanian",
        gz_size: 36_809_390,
        gz_sha256: "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91",
        plain_sha256: None,
    },
    PackDef {
        id: "tr-az",
        languages: &["tr", "az"],
        label: "Turkish, Azerbaijani",
        gz_size: 31_313_496,
        gz_sha256: "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78",
        plain_sha256: None,
    },
    PackDef {
        id: "he",
        languages: &["he"],
        label: "Hebrew",
        gz_size: 37_799_563,
        gz_sha256: "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365",
        plain_sha256: None,
    },
    PackDef {
        id: "ar",
        languages: &["ar"],
        label: "Arabic",
        gz_size: 31_288_180,
        gz_sha256: "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3",
        plain_sha256: None,
    },
    PackDef {
        id: "fa",
        languages: &["fa"],
        label: "Persian",
        gz_size: 35_815_690,
        gz_sha256: "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f",
        plain_sha256: None,
    },
    PackDef {
        id: "hi-mr-ur",
        languages: &["hi", "mr", "ur"],
        label: "Hindi, Marathi, Urdu",
        gz_size: 31_845_582,
        gz_sha256: "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed",
        plain_sha256: None,
    },
    PackDef {
        id: "bn",
        languages: &["bn"],
        label: "Bengali",
        gz_size: 35_834_382,
        gz_sha256: "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791",
        plain_sha256: None,
    },
    PackDef {
        id: "gu-bn-pa-si-or-as",
        languages: &["gu", "bn", "pa", "si", "or", "as"],
        label: "Gujarati, Bengali, Punjabi, Sinhala, Odia, Assamese",
        gz_size: 38_290_793,
        gz_sha256: "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d",
        plain_sha256: None,
    },
    PackDef {
        id: "ta-te-kn-ml",
        languages: &["ta", "te", "kn", "ml"],
        label: "Tamil, Telugu, Kannada, Malayalam",
        gz_size: 38_749_394,
        gz_sha256: "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853",
        plain_sha256: None,
    },
    PackDef {
        id: "id-ms",
        languages: &["id", "ms"],
        label: "Indonesian, Malay",
        gz_size: 31_307_736,
        gz_sha256: "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac",
        plain_sha256: None,
    },
    PackDef {
        id: "vi",
        languages: &["vi"],
        label: "Vietnamese",
        gz_size: 36_794_068,
        gz_sha256: "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe",
        plain_sha256: None,
    },
    PackDef {
        id: "th-lo",
        languages: &["th", "lo"],
        label: "Thai, Lao",
        gz_size: 36_804_870,
        gz_sha256: "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8",
        plain_sha256: None,
    },
    PackDef {
        id: "ja",
        languages: &["ja"],
        label: "Japanese",
        gz_size: 38_764_152,
        gz_sha256: "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
        plain_sha256: None,
    },
    PackDef {
        id: "ko",
        languages: &["ko"],
        label: "Korean",
        gz_size: 37_771_646,
        gz_sha256: "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0",
        plain_sha256: None,
    },
    PackDef {
        id: "zh",
        languages: &["zh"],
        label: "Chinese",
        gz_size: 37_248_428,
        gz_sha256: "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
        plain_sha256: None,
    },
    PackDef {
        id: "yue",
        languages: &["yue"],
        label: "Cantonese",
        gz_size: 39_728_127,
        gz_sha256: "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e",
        plain_sha256: None,
    },
    PackDef {
        id: "el",
        languages: &["el"],
        label: "Greek",
        gz_size: 35_845_004,
        gz_sha256: "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361",
        plain_sha256: None,
    },
    PackDef {
        id: "be",
        languages: &["be"],
        label: "Belarusian",
        gz_size: 36_771_925,
        gz_sha256: "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744",
        plain_sha256: None,
    },
    PackDef {
        id: "am",
        languages: &["am"],
        label: "Amharic",
        gz_size: 36_730_123,
        gz_sha256: "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827",
        plain_sha256: None,
    },
    PackDef {
        id: "mn",
        languages: &["mn"],
        label: "Mongolian",
        gz_size: 36_715_471,
        gz_sha256: "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295",
        plain_sha256: None,
    },
    PackDef {
        id: "my",
        languages: &["my"],
        label: "Burmese",
        gz_size: 35_838_550,
        gz_sha256: "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce",
        plain_sha256: None,
    },
    PackDef {
        id: "tg",
        languages: &["tg"],
        label: "Tajik",
        gz_size: 36_742_394,
        gz_sha256: "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69",
        plain_sha256: None,
    },
    PackDef {
        id: "uz",
        languages: &["uz"],
        label: "Uzbek",
        gz_size: 34_192_838,
        gz_sha256: "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546",
        plain_sha256: None,
    },
    PackDef {
        id: "kk-ky",
        languages: &["kk", "ky"],
        label: "Kazakh, Kyrgyz",
        gz_size: 37_766_858,
        gz_sha256: "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12",
        plain_sha256: None,
    },
    PackDef {
        id: "ka-hy",
        languages: &["ka", "hy"],
        label: "Georgian, Armenian",
        gz_size: 36_813_389,
        gz_sha256: "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b",
        plain_sha256: None,
    },
    PackDef {
        id: "lt-lv",
        languages: &["lt", "lv"],
        label: "Lithuanian, Latvian",
        gz_size: 36_807_639,
        gz_sha256: "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991",
        plain_sha256: None,
    },
    PackDef {
        id: "tk",
        languages: &["tk"],
        label: "Turkmen",
        gz_size: 36_778_359,
        gz_sha256: "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967",
        plain_sha256: None,
    },
    PackDef {
        id: "tt-ba",
        languages: &["tt", "ba"],
        label: "Tatar, Bashkir",
        gz_size: 37_754_681,
        gz_sha256: "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052",
        plain_sha256: None,
    },
    PackDef {
        id: "ku",
        languages: &["ku"],
        label: "Kurdish",
        gz_size: 36_787_158,
        gz_sha256: "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8",
        plain_sha256: None,
    },
];

pub fn pack(id: &str) -> Option<&'static PackDef> {
    PACKS.iter().find(|p| p.id == id)
}

pub fn default_pack() -> &'static PackDef {
    pack(DEFAULT_PACK).expect("default speech pack")
}

pub fn shared(id: &str) -> Option<&'static SharedDef> {
    SHARED.iter().find(|s| s.id == id)
}

/// Human name for a base language code, as used in Settings.
pub fn language_name(code: &str) -> &'static str {
    match code.split(['-', '_']).next().unwrap_or(code) {
        "af" => "Afrikaans",
        "am" => "Amharic",
        "ar" => "Arabic",
        "as" => "Assamese",
        "az" => "Azerbaijani",
        "ba" => "Bashkir",
        "be" => "Belarusian",
        "bg" => "Bulgarian",
        "bn" => "Bengali",
        "bs" => "Bosnian",
        "cs" => "Czech",
        "da" => "Danish",
        "de" => "German",
        "el" => "Greek",
        "en" => "English",
        "es" => "Spanish",
        "et" => "Estonian",
        "fa" => "Persian",
        "fi" => "Finnish",
        "fr" => "French",
        "gu" => "Gujarati",
        "he" => "Hebrew",
        "hi" => "Hindi",
        "hr" => "Croatian",
        "hu" => "Hungarian",
        "hy" => "Armenian",
        "id" => "Indonesian",
        "is" => "Icelandic",
        "it" => "Italian",
        "ja" => "Japanese",
        "ka" => "Georgian",
        "kk" => "Kazakh",
        "km" => "Khmer",
        "kn" => "Kannada",
        "ko" => "Korean",
        "ku" => "Kurdish",
        "ky" => "Kyrgyz",
        "lo" => "Lao",
        "lt" => "Lithuanian",
        "lv" => "Latvian",
        "mk" => "Macedonian",
        "ml" => "Malayalam",
        "mn" => "Mongolian",
        "mr" => "Marathi",
        "ms" => "Malay",
        "my" => "Burmese",
        "nl" => "Dutch",
        "no" => "Norwegian",
        "or" => "Odia",
        "pa" => "Punjabi",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ro" => "Romanian",
        "ru" => "Russian",
        "si" => "Sinhala",
        "sk" => "Slovak",
        "sl" => "Slovenian",
        "sq" => "Albanian",
        "sr" => "Serbian",
        "sv" => "Swedish",
        "ta" => "Tamil",
        "te" => "Telugu",
        "tg" => "Tajik",
        "th" => "Thai",
        "tk" => "Turkmen",
        "tr" => "Turkish",
        "tt" => "Tatar",
        "uk" => "Ukrainian",
        "ur" => "Urdu",
        "uz" => "Uzbek",
        "vi" => "Vietnamese",
        "yue" => "Cantonese",
        "zh" => "Chinese",
        _ => "Other",
    }
}
