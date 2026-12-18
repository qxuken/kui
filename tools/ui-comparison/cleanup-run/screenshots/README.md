# Post-cleanup screenshots

[Study](../../../../docs/ui-comparison-cleanup.md) · [Measurements](../suite.csv) · [Run the samples](../../README.md#native-metal-and-sample-apps)

These are individual windows captured at the end of the third measurement. Open an image to inspect it at full resolution. Each app runs independently, so counters and animation phases vary. Previous Kui is the saved release executable from immediately before the stability cleanup.

[Service health](#service-health) · [Build queue](#build-queue) · [Language preview](#language-preview) · [Changing text](#changing-text) · [Unchanged text](#unchanged-text) · [Idle](#idle) · [Grid](#grid)

## Service health

Twelve services, 240 sparkline bars, two degraded services and a changing request count.

| Kui | GPUI |
| --- | --- |
| [![Kui Service health](monitor-kui.png)](monitor-kui.png) | [![GPUI Service health](monitor-gpui.png)](monitor-gpui.png) |

| egui | iced |
| --- | --- |
| [![egui Service health](monitor-egui.png)](monitor-egui.png) | [![iced Service health](monitor-iced.png)](monitor-iced.png) |

| Electron | Previous Kui |
| --- | --- |
| [![Electron Service health](monitor-electron.png)](monitor-electron.png) | [![Previous Kui Service health](monitor-before.png)](monitor-before.png) |


## Build queue

Fourteen visible jobs, a highlighted sixth row and the corresponding summary at the bottom.

| Kui | GPUI |
| --- | --- |
| [![Kui Build queue](queue-kui.png)](queue-kui.png) | [![GPUI Build queue](queue-gpui.png)](queue-gpui.png) |

| egui | iced |
| --- | --- |
| [![egui Build queue](queue-egui.png)](queue-egui.png) | [![iced Build queue](queue-iced.png)](queue-iced.png) |

| Electron | Previous Kui |
| --- | --- |
| [![Electron Build queue](queue-electron.png)](queue-electron.png) | [![Previous Kui Build queue](queue-before.png)](queue-before.png) |


## Language preview

Compare counter placement on the Arabic and Hebrew rows, marks on the Indic rows and emoji fallback.

| Kui | GPUI |
| --- | --- |
| [![Kui Language preview](scripts-kui.png)](scripts-kui.png) | [![GPUI Language preview](scripts-gpui.png)](scripts-gpui.png) |

| egui | iced |
| --- | --- |
| [![egui Language preview](scripts-egui.png)](scripts-egui.png) | [![iced Language preview](scripts-iced.png)](scripts-iced.png) |

| Electron | Previous Kui |
| --- | --- |
| [![Electron Language preview](scripts-electron.png)](scripts-electron.png) | [![Previous Kui Language preview](scripts-before.png)](scripts-before.png) |


## Changing text

Twenty-five rows. Each counter increments on every view.

| Kui | GPUI |
| --- | --- |
| [![Kui Changing text](text-kui.png)](text-kui.png) | [![GPUI Changing text](text-gpui.png)](text-gpui.png) |

| egui | iced |
| --- | --- |
| [![egui Changing text](text-egui.png)](text-egui.png) | [![iced Changing text](text-iced.png)](text-iced.png) |

| Electron | Previous Kui |
| --- | --- |
| [![Electron Changing text](text-electron.png)](text-electron.png) | [![Previous Kui Changing text](text-before.png)](text-before.png) |


## Unchanged text

Same labels on every animation tick.

| Kui | GPUI |
| --- | --- |
| [![Kui Unchanged text](repeat-kui.png)](repeat-kui.png) | [![GPUI Unchanged text](repeat-gpui.png)](repeat-gpui.png) |

| egui | iced |
| --- | --- |
| [![egui Unchanged text](repeat-egui.png)](repeat-egui.png) | [![iced Unchanged text](repeat-iced.png)](repeat-iced.png) |

| Electron | Previous Kui |
| --- | --- |
| [![Electron Unchanged text](repeat-electron.png)](repeat-electron.png) | [![Previous Kui Unchanged text](repeat-before.png)](repeat-before.png) |


## Idle

The same initial counters, with animation stopped.

| Kui | GPUI |
| --- | --- |
| [![Kui Idle](idle-kui.png)](idle-kui.png) | [![GPUI Idle](idle-gpui.png)](idle-gpui.png) |

| egui | iced |
| --- | --- |
| [![egui Idle](idle-egui.png)](idle-egui.png) | [![iced Idle](idle-iced.png)](idle-iced.png) |

| Electron | Previous Kui |
| --- | --- |
| [![Electron Idle](idle-electron.png)](idle-electron.png) | [![Previous Kui Idle](idle-before.png)](idle-before.png) |


## Grid

One hundred rows of one hundred individual cells. The colored square should fill 500 × 500 logical pixels.

| Kui | GPUI |
| --- | --- |
| [![Kui Grid](grid-kui.png)](grid-kui.png) | [![GPUI Grid](grid-gpui.png)](grid-gpui.png) |

| egui | iced |
| --- | --- |
| [![egui Grid](grid-egui.png)](grid-egui.png) | [![iced Grid](grid-iced.png)](grid-iced.png) |

| Electron | Previous Kui |
| --- | --- |
| [![Electron Grid](grid-electron.png)](grid-electron.png) | [![Previous Kui Grid](grid-before.png)](grid-before.png) |
