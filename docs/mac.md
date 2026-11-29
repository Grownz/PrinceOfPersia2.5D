# The Macintosh version as a data source (prototype)

The remake can run on the data of the Macintosh version (Brøderbund 1992, colour release) instead of the DOS files: levels,
sounds, music, the animation tables and the colour graphics all come from the user's own Mac disk image. Code:
`crates/pop-core/src/mac/` (reader and converter), `crates/pop-core/src/vfs.rs` (in-memory files), the startup choice in
`crates/pop-app/src/main.rs`.

## Where the Mac data is found

1. `POP_MAC_IMG`: the disk image file, or a folder holding it.
2. A folder `Original_data_mac` next to the exe.
3. A folder `Original_data_mac` in the current folder.

In a folder every file of 0.4 to 200 MB is checked by content, not by name (`.img`, `.dsk`, `.hfs`, anything): it must be a
classic HFS volume (MDB signature `BD` at byte 1024, raw or behind an 84-byte DiskCopy 4.2 header) with a file
`Prince of Persia` whose resource fork has `LEVL` resources. The graphics come from the file `Persia(COLOR)` on the same
volume (without it the volume still gives levels, sounds and tables, but the app needs the graphics DATs, see Limits).

## Which source is used

- Only the DOS files found: DOS, as before. Only a Mac image found: Mac, silently.
- Both found: `POP_DATA_SOURCE=pc|mac`, else `"data_source"` in settings.json, else a small window asks once (1 = PC,
  2 = Mac), saves the answer and restarts. Settings > Graphics > Original data switches later (applies at the next start:
  levels, sprites and tables are loaded once at start-up). The value of a source that was not found cannot be picked.
- Neither: the missing-data window offers the Internet Archive downloads: D = PC (DOS), M = Macintosh (below).

## Download

`getdata.rs` fetches the item <https://archive.org/details/PrinceOfPersia_img> (Brøderbund 1992, colour, uploaded 2023): its
file `PrinceOfPersia.img` is a raw HFS image of 6,291,456 bytes (SHA-1 `c4c43663409d8db8e96fc51358016150f23cc439`, MD5
`ff4a991d2172ea19d63bd62aa836085c` in the item's metadata), identical to the reference image of this project (size, MD5 and SHA-1
compared). It needs no unwrapping (no zip, no DiskCopy header); the app checks size and SHA-1, copies it to
`Original_data_mac\PrinceOfPersia.img` next to the exe and verifies that the loader reads it (`mac::find_image`), else the file is
removed and the error shown. From the missing-data window (M) or Settings > Downloads ("Original game (Macintosh)": download,
cancel, delete; a restart applies it). The other files of the item (cover screenshots, torrent, metadata) are not fetched.

## How it works

Nothing is written to disk. `Mac::files` converts the image into the DOS file names and formats in memory and
`vfs::mount(<image path>, files)` serves them: the data folder of the app (`data_dir()`) is the image path, and every
`Dat::open("<dir>/KID.DAT")` / `Exe::open("<dir>/PRINCE.EXE")` reads the converted bytes. All loaders stay unchanged.

| DOS file | made from | how |
|---|---|---|
| LEVELS.DAT 2000..2015 | `LEVL` 0..15 (2304 B) | bytes 0..2119 + 2136..2304 + 18 zero bytes; equal to DOS in every byte that is read (the golden hashes match: `level_golden_mac`) |
| DIGISND1.DAT 10000+n | `snd ` 5000+n, `csnd` 5000+n | `snd `: the sampled header's 8-bit samples as stored; `csnd`: u32 length + LZSS (flag 1 = literal, match `len = (b1>>4)+3`, `dist = 4096-((b1&15)<<8|b2)`), 36-byte header, signed deltas from 60. Rate 11127 Hz. Sound 15 loops (type 0x81). Effects 0..23, 38, 44..49, 51 |
| MIDISND1.DAT 10000+n | `MIDI` 4000+n | SMF as stored; 4057 = cue 56 (4056 and 4060 have no DOS cue). `Smf::remap_mac` maps the 28 Mac instruments to AdLib patches / General MIDI programs (table approved by ear) |
| MACSND.DAT 10000+n | `INST` n (0..27) + the `snd ` it names | the 28 sampled instruments of the music for the sampler (docs/audio.md 4.1): u32 LE rate, loop start, loop end, root key, base note, 8-bit unsigned samples; none for the dummies 12 and 25 |
| PRINCE.EXE (tables only) | `DATA` 0 + `ZERO` 0 | see "Tables" |
| KID, GUARD, FAT, SKEL, SHADOW, VIZIER, PRINCE, TITLE, PV, VDUNGEON, VPALACE .DAT; GUARD1/2.DAT | `SHPD`/`SHPT` of Persia(COLOR) | see "Graphics" |

### Tables (PRINCE.EXE)

CODE 1 copies `DATA` 0 word by word below A5; after each zero word `ZERO` 0 gives the number of further zero bytes. The result
(27112 bytes, A5 = its end) holds every table the engine reads from PRINCE.EXE (`exe.rs`), at these offsets of the 1992
release:

| table | Mac globals offset | layout | against DOS |
|---|---|---|---|
| kid frames (241) | 5243 | 6-byte records, byte 0 unused, then image, sword, dx, dy, flags | identical |
| guard frames (41) | 6695 | same | identical (frame 40 overlaps the cutscene table, as in DOS) |
| cutscene frames (86) | 6935 | same | identical |
| sword positions (51) | 7452 | 4 bytes: image, dx, dy, unused | Mac values (the Mac swords are drawn differently) |
| sound priorities (57) | 8922 | 1 byte per sound | one difference: sound 24 |
| sequence code | 23914..26316 | DOS opcodes; jump = `FF label` / `F7 label`, padded to an even address | 110 of 114 sequences do the same as DOS; 27, 70, 100, 111 differ (Mac changes, e.g. a step of 13 instead of 12 in 111) |
| label table | 26316 | u32 A5-relative pointer per label (169), entry 0 unused | - |
| sequence starts | after the labels | 1 byte per sequence: its label | - |

A label's own spot carries a jump to the next instruction (dropped in the conversion); the other jumps are relocated to DOS
offsets. `exe::synthesize` writes all tables into a PRINCE.EXE-shaped buffer at their v1.1 places. Another Mac build (A5 world
of a different size) is refused (`Mac::exe` returns None).

### Graphics

`SHPD` (u32 data-fork offset, packed size, unpacked size) and `SHPT` (u32 offset per slot, `FFFFFFFF` empty) describe 19
blocks. A block is LZSS-packed (flag 1 = match: big-endian word, `len = (w>>12)+3`, `dist = (w&0xFFF)+1`). A shape is an
8-byte header (width, height, dx, dy) and a token stream (`shapes.rs`: runs, literals, skips, nested loops, bit 7 = next
row). All 820 colour shapes decode. Pixels index clut 2000 (201 entries).

Block -> DOS ids: 400 -> KID.DAT 400+i; 1750/2750/3750/4750/5750 -> GUARD/SKEL/FAT/SHADOW/VIZIER 750+i; 150 -> PRINCE.DAT
150+i (torch flames, sword gleam, potions, sparkles); 700 -> PRINCE.DAT 700+i (swords, index-aligned, unverified); 40/50 ->
TITLE.DAT; 800/850/900/950/960 -> PV.DAT; 1200 / 2200 (dungeon / palace tiles) -> 200+i and 1200+i (measured: the slots
match the DOS images at both bases by size ratio 2.0); 1360 / 2360 -> 360+i.

The colour art is drawn at twice the DOS size. The converter halves every shape (2x2 cell -> the most common opaque index
when at least two are opaque) and stores it as an 8-bit image (flags `0x7000`, `image::decode` bpp 8) with a 256-entry 8-bit
palette resource (byte 2 = `0x88`, `image::palette`): the clut, and index 255 = clut colour 0 (white), because 0 means
transparent. So every place that turns image pixels into world units, voxels, collision boxes or textures works unchanged,
in classic and enhanced mode, sprites and voxels.

The full 2x shape rides along (`mac::image8`): flags bit 7 (`image::NATIVE`, 0x80; no DOS image has it, checked by
`all_images_decode` over all 1347 decodable DOS images) is set and u16 height, u16 width and the 2x pixels follow the DOS-size
pixels. `image::decode` ignores the tail, so its result is the same as before the 2x work (the DOS-size image is still built by
`mac::halve`; block 150's black is cleared after the halving as before, and also in the 2x pixels); `image::decode_native`
returns the 2x image with `Image.scale = 2` (`Image::dos_size` = pixels / scale), for a DOS image the same as `decode` with
scale 1. `image::image_sizes` (the sim's frame sizes) reads the DOS-size header, so the sim sees exactly what it saw before.
The 640 x 400 pictures make a resource of 256 KB: the DAT index keeps the low 16 bits of the size, `Dat::from_bytes` takes the
gap to the next resource when it is larger by whole multiples of 65536. The Mac shape header's own dx / dy are not used (the
frame tables' dx / dy are DOS units and stay).

Who draws at 2x (`decode_native`; positions and sizes stay in DOS px, a 2x image counts half its pixels):

- Title and story pictures (`flow::title_pics`): the canvas is 320 x 200 times the scale of TITLE 51 (640 x 400 for the Mac),
  layer positions and the wipe in DOS px. The Mac story pages 42..45 are white text blocks (510 x 272 for page 42 = 255 x 136 DOS)
  over the 640 x 400 frame 41, at the DOS positions; the PC canvas stays 320 x 200.
- Sprites (`kid::material_for`): kid, guards (palettes unchanged), shadow, swords. The anchor comes from the logic size
  (`Env::size_of`) as before; an odd-sized 2x image is half a DOS px narrower or shorter than that and is drawn from the anchor edge.
- Tiles (`tiles::TileSet::load`): every image of a set is brought to the set's largest scale (`Image::at_scale`), so composites
  (floor = base + right piece + lip, dungeon wall block = face 64 x 120 + strip, palace wall = rectangles + speckle strips at
  scale k, `palace_wall(.., k)`) never mix scales. Floor rows, the exit frame height, the back-decor cut and the wall face size
  scale with k; `Tex.w / h` are DOS px, so room.rs is unchanged. Atlas: 2x art is enlarged twice (cs 2: one MMPX pass, relief
  normal map from the art as it is, ns 1) instead of 4x, the same texels per DOS px (the Mac atlas is 139 MB instead of 156 MB;
  cs 4 on 2x art would be about 625 MB). Colour statistics (`mac_wall_palette`) and the exit gap use the DOS-size images, as the
  minimap does.
- Princess chamber (`cutscene::chamber_parts` with Mac data): PV 951 and the column piece 952 at 640 x 400 (`layer` takes the rect
  in DOS px), and every cutscene sprite material (`cutscene::material`: actors, hourglass, sand, sprite flames).

Still at the DOS size: the voxel figures (built from `decode`), the voxel objects and columns, the items (potions, floor sword,
skeleton, bubbles, voxel flames: items.rs), the DOS chamber's bed (its carpet is completed in DOS pixels) and the minimap (a
half-size thumbnail of the room: 2x art would only change its box filter, not add detail). Measured on level 1 / 4 in enhanced
mode with sprites (POP_BENCH 900 frames, RTX 3090, 1280 x 720): 5.70 / 7.10 ms before, 5.71..5.74 / 7.09..7.11 ms after. Guard colours: PRINCE.DAT resource 10 holds 8 whole palettes, each clut
2000 with the 13 entries of clut 3000+c at index 105 (the guard shapes use exactly the indices 103..117, almost all 105..117, and clut 3000+c entries 0/1 are the skin tones of 105/106: the range fits; which c matches which DOS colour is not verified).

## Limits of the prototype

- The voxel figures, objects, items and the minimap use the halved art (see "Graphics"). A voxel figure from the 2x art would
  have four times the voxels.
- The Mac art is redrawn, not traced: offsets and sizes differ from DOS by a pixel or two; the DOS draw positions (frame
  table, tile layout code) are used as they are, so some tiles and sprites sit slightly off.
- Missing on the Mac (no equivalent, the app falls back or leaves it out): the AdLib instrument bank (PRINCE.DAT 1: with
  a DOS copy found as well (POP_DATA, Original_data, data_path) the "adlib" and "synth" sets play the Mac MIDI through it;
  Mac only: no OPL music, the Mac sampler plays the music instead: the "mac" set "Mac samples", and "adlib" / "synth" fall back to it; the "soundfont" set plays it too), PC-speaker sounds (IBM_SND1/2), the DOS
  tile images without a Mac slot (21 per environment: 232, 234, 350, 351, 361..377 of the second palette), PV.DAT 980/981,
  PRINCE.DAT 2, the cutscene palettes as separate resources (all Mac art uses clut 2000), the BW and LC packs (only COLOR
  is converted).
- Palace walls: the DOS wall pattern (brick rectangles from palette 360 indices 1..4 / 6..9 plus the speckle strips) is kept,
  but with the Mac data its colours come from the Mac's own palace wall block (VPALACE 361 = PalaceBlocks slot 1, the
  sandstone tones of at least 5 %) and strips (`tiles::mac_wall_palette`, also the minimap). The brick layout is the DOS
  one, not the Mac block's drawing.
- Title: the Mac's picture (TITLE 51, 574 x 352) is only the picture; it is drawn centred at the top of frame 41, as the
  Mac shows it. The overlays (52..55) and story pages keep the DOS positions.
- Princess chamber (cutscenes, the title screen's set): the Mac's picture PV 951 (Chamber1, 640 x 400, drawn at that size) is a complete painted
  room: bed with pillows and carpet, perspective floor, arcade, both front columns, the four thin columns, the far wall with its arched
  windows, the left window and two empty brass wall lamps (cups with horns at x 79/85 and 291/297, rim on line 121). The DOS 951 is only
  arcade + black wall + floor, and the remake builds the rest in 3D around DOS pixel coordinates (thin and front column cut-outs, dotted
  band, black far wall, stars, bed PV 981, palace floor slabs, torch holder). With Mac data (`cutscene::mac()`, a mounted image) that is all
  skipped and the set is a flat backdrop: 951 whole on the plane of the torches, mirrored sideways for wide views (so the bed repeats
  mirrored at the far left of a very wide window). Kept: the actors (Mac art), the hourglass and sand (PV 953..962, from Mac block
  Chamber2, which is index-aligned with DOS 950 + i; it was mapped to 960 before, which put the column piece in the sand stream's
  place), the flames, embers, dust and `TorchLight`s at the painted cups (`MAC_TORCH_X`, `MAC_TORCH_BOTTOM`), and the right front
  column piece PV 952 (16 x 91, fitted at (237, 109), in front of the actors, so figures walk behind that column). The left front
  column and the bed stay behind the actors (the princess lies on the painted bed). Not done for a full 3D Mac chamber: cut the thin
  and front columns out of the Mac picture (its palette indices differ from DOS, so the DOS index tests do not apply), make the bed and
  carpet a floor mesh from the picture rows, add torch holders from the Mac wall-lamp art or the cup pixels, and light the backdrop
  by the torches in enhanced mode (it is unlit: the actors are lit, the room is as painted).
- Sword blood uses palette entries 253 / 254 of the Mac palette (unused); potion bubbles take the shape of the Mac
  sparkles (any opaque pixel).
- Fork reading follows the three extents of the catalog record only (the extents overflow file is not read); enough for the
  known image.
