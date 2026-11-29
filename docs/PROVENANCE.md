# Provenance

## What is original (and never redistributed)

The DOS game Prince of Persia (1990): `PRINCE.EXE`, `LEVELS.DAT`, `KID.DAT`, the guard, title, palace/dungeon and sound
`.DAT` files and everything inside them (level layouts, sprites, palettes, animation and frame tables, digitized sounds,
PC-speaker tunes). These are copyrighted by their owners. None of them is committed to this repository
(`Original_data/` is in `.gitignore`), none is embedded in the binary, and the packaging script (`tools/package.ps1`)
packs only the exe and a README and refuses any other file.

At run time the app reads the user's own copy (see "Supplying the data" below). Tables the engine needs from
`PRINCE.EXE` (frame tables, sequences, sword table) are read from that copy when the game starts, not copied into the
source code. Where the source quotes addresses or constants (`0000:4DA2`, `ds:2BBA`, ...), they are references for
verification; some small tables (for example the 16 EGA colours in `main.rs`) are stated in code with a test that checks
them against the user's exe when it is present.

## What is ours

- All Rust code in `crates/` (the headless simulation `pop-core`, the Bevy app `pop-app`) and the tools in `tools/`.
- The synthesized sound effects (`crates/pop-app/src/synth.rs`): generated procedurally at start-up, no samples.
  The game's own sounds are used only when the user selects `"sound": "original"` / `POP_SOUND=original`.
- The procedural 3D room geometry (`crates/pop-app/src/room.rs`): boxes and colours, no textures from the game.
- The documentation in `docs/`.

The character sprites and the title picture shown in the app are decoded at run time from the user's own data files.

The same holds for the Macintosh version (docs/mac.md): the user's own disk image is read at start-up and converted in
memory (levels, sounds, music, tables, colour graphics); nothing from it is written to disk, committed or embedded. The
converter knows only formats and offsets (where a table sits in the Mac globals), no game content. This includes the Mac
music sampler (docs/audio.md 4.1): the instrument samples are read from the user's image at run time and rendered in memory;
no sample, rendered clip or WAV of the original audio is stored in the repository or a release.

## Sources consulted

- Disassembly of the user's own copy of `PRINCE.EXE` (behaviour, timings, tables); findings are recorded in
  `docs/mechanics.md`, `docs/edge_cases.md` and the other notes in `docs/`, marked VERIFIED or UNVERIFIED.
- Third-party open-source reimplementations (for example SDLPoP) were consulted for documentation of the file formats
  only, as the project rules in `ROADMAP.md` allow; the behaviour reference is the exe itself. Places where a detail follows such a source
  without being checked against the exe are marked UNVERIFIED in the code.

## Supplying the data

Copy the files of your own DOS installation into a folder named `Original_data` next to the exe (or in the current
folder), or point `POP_DATA` or `"data_path"` in `settings.json` at the folder. Required: `LEVELS.DAT`, `PRINCE.EXE`,
`KID.DAT`; the guard, title and sound files are needed for the full game. Without the data the app shows a message
listing the folders it searched instead of starting, and offers to download a copy from the Internet Archive: the DOS version
(<https://archive.org/details/PERSIA_VGA>, `PERSIA.zip`) into `Original_data`, or the Macintosh version
(<https://archive.org/details/PrinceOfPersia_img>, the raw disk image `PrinceOfPersia.img`, 6,291,456 bytes, SHA-1
`c4c43663409d8db8e96fc51358016150f23cc439` as the item's metadata lists it) into `Original_data_mac`, both next to the exe;
Settings > Downloads offers the same. Both items are user uploads: this project neither hosts nor licenses them, and the user
carries the responsibility ("User confirms that they will comply with the licenses in accordance with the laws of their
country."). That only happens after the user confirms the licence sentence, and the app fetches nothing else. The code requires `LEVELS.DAT`, `PRINCE.EXE`, `KID.DAT`, `PRINCE.DAT`,
`GUARD.DAT`, `GUARD1.DAT`, `GUARD2.DAT`, `FAT.DAT`, `SKEL.DAT`, `VIZIER.DAT` and `SHADOW.DAT` (`REQUIRED` in `main.rs`).
