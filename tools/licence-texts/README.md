# Licence texts for parts that ship none

Some crates declare a licence in their metadata but leave the text out of the package (often every crate of one
project shares the text at its repository's root). The licence audit (`tools/licence_audit.py`) copies the text from
here for them, by the crate's `repository`: `github.com/<owner>/<repo>` is the folder `github.com__<owner>__<repo>/`,
in lower case (crates spell one owner differently).
Each text is the project's own, from its repository:

| Folder | Text from | Fetched |
|--|--|--|
| github.com__ratatui__ratatui | https://github.com/ratatui/ratatui/blob/main/LICENSE | 16 Dec 2026 |
| github.com__wez__wezterm | https://github.com/wez/wezterm/blob/main/LICENSE.md | 16 Dec 2026 |
| github.com__dioxuslabs__dioxus | https://github.com/DioxusLabs/dioxus (LICENSE-APACHE, LICENSE-MIT) | 16 Dec 2026 |
| github.com__bearcove__arborium | https://github.com/bearcove/arborium (LICENSE-APACHE, LICENSE-MIT, LICENSES.md) | 16 Dec 2026 |
| github.com__rustwasm__gloo | https://github.com/rustwasm/gloo (LICENSE-APACHE, LICENSE-MIT) | 16 Dec 2026 |
| github.com__agentclientprotocol__rust-sdk | https://github.com/agentclientprotocol/rust-sdk (LICENSE) | 16 Dec 2026 |
| github.com__agentclientprotocol__agent-client-protocol | https://github.com/agentclientprotocol/agent-client-protocol (LICENSE) | 16 Dec 2026 |
| github.com__ealmloff__dioxus-code | https://github.com/ealmloff/dioxus-code (LICENSE) | 16 Dec 2026 |
| github.com__henquist__realfft | https://github.com/HEnquist/realfft (LICENSE) | 16 Dec 2026 |
| github.com__knurling-rs__defmt | https://github.com/knurling-rs/defmt (LICENSE-APACHE, LICENSE-MIT) | 16 Dec 2026 |
| github.com__apache__opendal | https://github.com/apache/opendal (LICENSE, NOTICE) | 20 Dec 2026 |
| github.com__google__flatbuffers | https://github.com/google/flatbuffers (LICENSE) | 20 Dec 2026 |
| github.com__lance-format__lance | https://github.com/lance-format/lance (LICENSE) | 20 Dec 2026 |
| github.com__lance-format__lance-namespace | https://github.com/lance-format/lance-namespace (LICENSE); for lance-namespace-reqwest-client, whose metadata names no repository (tools/licence-overrides.toml) | 20 Dec 2026 |
| github.com__lancedb__lancedb | https://github.com/lancedb/lancedb (LICENSE) | 20 Dec 2026 |
| github.com__leptos-rs__leptos | https://github.com/leptos-rs/leptos (LICENSE) | 20 Dec 2026 |
| github.com__lindera__lindera | https://github.com/lindera/lindera (LICENSE) | 20 Dec 2026 |
| github.com__messense__jieba-rs | https://github.com/messense/jieba-rs (LICENSE) | 20 Dec 2026 |
| github.com__nugine__simd | https://github.com/Nugine/simd (LICENSE) | 20 Dec 2026 |
| github.com__zowens__crc32c | https://github.com/zowens/crc32c (LICENSE-APACHE, LICENSE-MIT) | 20 Dec 2026 |
| github.com__dioxuslabs__manganis | https://github.com/DioxusLabs/dioxus (LICENSE-APACHE, LICENSE-MIT): manganis's own repository is gone, and manganis now lives in dioxus (packages/manganis) | 20 Dec 2026 |
| github.com__hyperium__tonic | https://github.com/hyperium/tonic (LICENSE), at the commit tonic-prost 0.14.6 was published from | 28 Dec 2026 |
| github.com__seaweedfs__seaweedfs | https://github.com/seaweedfs/seaweedfs (LICENSE), at 4.52 | 28 Dec 2026 |

## Projects that publish no licence text

These declare a licence in their crate metadata, but neither their package nor their repository (checked 16 Dec 2026)
holds its text. We ship the standard SPDX text (from github.com/spdx/license-list-data). Where the crate offers a
choice, we take the option that needs no named holder. Otherwise the holder is the crate's listed author:

| Folder | Crates | Declared | Text shipped |
|--|--|--|--|
| github.com__demonthos__sledgehammer_bindgen | sledgehammer_bindgen, sledgehammer_bindgen_macro | MIT | MIT, "Copyright (c) Evan Almloff" (the crates' `authors`) |
| github.com__demonthos__sledgehammer_utils | sledgehammer_utils | MIT | MIT, "Copyright (c) Evan Almloff" (the crate's `authors`) |
| github.com__dioxuslabs__warnings | warnings, warnings-macro | MIT OR Apache-2.0 | Apache-2.0 (names no holder) |
| github.com__y0zong__content-disposition | content_disposition | MIT OR 0BSD | 0BSD (asks for no notice) |
| github.com__sam-osamu__com.kanaria | kanaria | MIT | MIT, "Copyright (c) osamu" (the crate's `authors`); its repository and its owner's account are gone (checked 20 Dec 2026) |
