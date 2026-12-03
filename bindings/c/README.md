# gc-card C99 ABI

Drop-in C99 / C++17 bindings (`gc_card.h`) providing Dolphin-compatible GameCube memory card (`CARD*`) symbols backed by GCI folders, with decoupled host lifecycle hooks (`gc_card_configure`, `gc_card_set_dir`, `gc_card_deliver`, `gc_card_reset`).

## Build from source

```sh
cargo build --release --locked -p gc-card-c
```

Produces `target/release/libgc_card.{a,so,dylib}` (or `gc_card.{lib,dll}` on Windows) alongside `include/gc_card.h`.
