// Shared data and row specifications. Every adapter creates real UI elements
// for all cells, including the twenty sparkline bars in each dashboard row.
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sample {
    Monitor,
    Queue,
    Scripts,
}

const INK: u32 = 0x132235;
const BLUE: u32 = 0x2447b7;
const MID: u32 = 0x50637e;
const SUB: u32 = 0xe9eef6;
const WHITE: u32 = 0xffffff;
const MINT: u32 = 0x087762;
const GOLD: u32 = 0xb14b13;
const ROW: u32 = 0xf6f8fb;
const SELECTED: u32 = 0xdde8ff;

pub struct Cell {
    pub width: u16,
    pub size: u16,
    pub color: u32,
    // For bars the size is the bar height and color is its fill.
    pub text: Option<Cow<'static, str>>,
}

fn label(width: u16, size: u16, color: u32, text: impl Into<Cow<'static, str>>) -> Cell {
    Cell {
        width,
        size,
        color,
        text: Some(text.into()),
    }
}

fn stripe(i: u32) -> u32 {
    if i % 2 == 0 { WHITE } else { ROW }
}

const SERVICES: [&str; 12] = [
    "Ingress",
    "Identity",
    "Payments",
    "Catalog",
    "Search",
    "Warehouse",
    "Messaging",
    "Accounts",
    "Analytics",
    "Delivery",
    "Storage",
    "Webhooks",
];
const TITLES: [&str; 8] = [
    "Refresh search index",
    "Rebuild preview images",
    "Publish release candidate",
    "Reconcile inventory",
    "Sync user directory",
    "Import activity events",
    "Run integration tests",
    "Export analytics snapshot",
];
const SCRIPTS: [(&str, &str); 15] = [
    ("English", "Build complete"),
    ("French", "Mise à jour terminée"),
    ("Greek", "Η ενημέρωση ολοκληρώθηκε"),
    ("Ukrainian", "Оновлення завершено"),
    ("Vietnamese", "Cập nhật hoàn tất"),
    ("Arabic", "اكتمل التحديث"),
    ("Hebrew", "העדכון הושלם"),
    ("Hindi", "अपडेट पूरा हुआ"),
    ("Bengali", "আপডেট সম্পন্ন হয়েছে"),
    ("Thai", "อัปเดตเสร็จแล้ว"),
    ("Japanese", "更新が完了しました"),
    ("Chinese", "更新已完成"),
    ("Korean", "업데이트 완료"),
    (
        "Combining",
        "Cafe\u{301} • nai\u{308}ve • A\u{30a}ngstro\u{308}m",
    ),
    ("Emoji", "👩🏽‍💻   🇯🇵   👨‍👩‍👧   🛰️"),
];

impl Sample {
    pub fn parse(mode: &str) -> Option<Self> {
        match mode {
            "monitor" => Some(Self::Monitor),
            "queue" => Some(Self::Queue),
            "scripts" => Some(Self::Scripts),
            _ => None,
        }
    }

    pub fn rows(self, n: u32, mut row: impl FnMut(u16, u32, &[Cell])) {
        let (title, badge) = match self {
            Self::Monitor => ("Service health", "LIVE METRICS"),
            Self::Queue => ("Build queue", "100,000 JOBS"),
            Self::Scripts => ("Language preview", "15 SAMPLES"),
        };
        // Every row has a 20 px left inset and 600 px of content.
        row(
            60,
            INK,
            &[
                label(94, 14, 0x86e5d1, "ORBIT"),
                label(388, 22, WHITE, title),
                label(118, 12, 0xc6d5ee, badge),
            ],
        );
        match self {
            Self::Monitor => {
                row(
                    46,
                    SUB,
                    &[
                        label(145, 15, INK, "12 services"),
                        label(145, 15, MINT, "10 healthy"),
                        label(145, 15, GOLD, "2 degraded"),
                        label(165, 15, BLUE, format!("{} req/s", 18260 + n % 1000)),
                    ],
                );
                row(
                    32,
                    WHITE,
                    &[
                        label(128, 11, MID, "SERVICE"),
                        label(188, 11, MID, "LAST 20 SAMPLES"),
                        label(88, 11, MID, "P95"),
                        label(94, 11, MID, "REQ/S"),
                        label(102, 11, MID, "HEALTH"),
                    ],
                );
                let mut cells = Vec::with_capacity(25);
                for (i, service) in SERVICES.iter().enumerate() {
                    let i = i as u32;
                    let slow = i == 2 || i == 9;
                    let accent = if slow { GOLD } else { MINT };
                    cells.clear();
                    cells.push(label(128, 14, INK, *service));
                    for j in 0..20 {
                        let t = (n / 6 + j + i * 5) % 31;
                        let size = 4 + ((t * t + i * 19) % 17) as u16;
                        let color = match (slow, j % 2) {
                            (true, 0) => 0xf09c63,
                            (true, _) => 0xd97135,
                            (false, 0) => 0x40bea5,
                            (false, _) => 0x149683,
                        };
                        cells.push(Cell {
                            width: 8,
                            size,
                            color,
                            text: None,
                        });
                    }
                    cells.push(label(28, 12, MID, ""));
                    cells.push(label(
                        88,
                        13,
                        INK,
                        format!(
                            "{} ms",
                            (if slow { 230 } else { 14 }) + (n / 3 + i * 13) % 39
                        ),
                    ));
                    cells.push(label(
                        94,
                        13,
                        MID,
                        format!("{}", 800 + (i * 143 + n / 4) % 1800),
                    ));
                    cells.push(label(
                        102,
                        13,
                        accent,
                        if slow { "Degraded" } else { "Healthy" },
                    ));
                    row(32, stripe(i + 1), &cells);
                }
                row(
                    38,
                    SUB,
                    &[
                        label(360, 12, MID, "Production    /    All regions"),
                        label(240, 12, BLUE, format!("Sample {:06}", n)),
                    ],
                );
            }
            Self::Queue => {
                row(
                    32,
                    SUB,
                    &[
                        label(85, 11, MID, "JOB"),
                        label(250, 11, MID, "TASK"),
                        label(105, 11, MID, "OWNER"),
                        label(85, 11, MID, "TIME"),
                        label(75, 11, MID, "STATE"),
                    ],
                );
                let first = (n / 5) % 99987;
                for i in 0..14 {
                    let id = first + i;
                    let (state, color) = match id % 7 {
                        0 => ("Retry", GOLD),
                        1 | 2 => ("Active", BLUE),
                        _ => ("Passed", MINT),
                    };
                    row(
                        30,
                        if i == 5 { SELECTED } else { stripe(i) },
                        &[
                            label(85, 13, MID, format!("#{:05}", id)),
                            label(250, 14, INK, TITLES[id as usize % 8]),
                            label(
                                105,
                                13,
                                MID,
                                ["Mina", "Ari", "Theo", "Nora", "Lee"][id as usize % 5],
                            ),
                            label(85, 13, MID, format!("{}m {:02}s", id % 9, (id * 13) % 60)),
                            label(75, 13, color, state),
                        ],
                    );
                }
                row(
                    48,
                    INK,
                    &[
                        label(136, 13, 0x86e5d1, format!("Selected #{:05}", first + 5)),
                        label(332, 14, WHITE, TITLES[(first as usize + 5) % 8]),
                        label(132, 12, 0xc6d5ee, format!("Tick {:06}", n)),
                    ],
                );
            }
            Self::Scripts => {
                row(
                    32,
                    SUB,
                    &[
                        label(156, 11, MID, "LANGUAGE"),
                        label(444, 11, MID, "SAMPLE WITH COUNTER"),
                    ],
                );
                for (i, (name, text)) in SCRIPTS.iter().enumerate() {
                    row(
                        28,
                        stripe(i as u32),
                        &[
                            label(156, 13, MID, *name),
                            label(444, 15, INK, format!("{text}   {:05}", n % 100000)),
                        ],
                    );
                }
                row(
                    48,
                    INK,
                    &[label(
                        600,
                        13,
                        0xc6d5ee,
                        "Default fonts    /    Direction, fallback, combining marks and emoji",
                    )],
                );
            }
        }
    }
}

#[test]
fn rows_fit_and_use_the_expected_working_set() {
    for (mode, expected) in [
        (Sample::Monitor, 314),
        (Sample::Queue, 81),
        (Sample::Scripts, 36),
    ] {
        let (mut h, mut count) = (0, 0);
        mode.rows(264, |height, _, cells| {
            assert_eq!(cells.iter().map(|c| c.width).sum::<u16>(), 600);
            h += height;
            count += cells.len();
        });
        assert_eq!(h, 560);
        assert_eq!(count, expected);
    }
}
