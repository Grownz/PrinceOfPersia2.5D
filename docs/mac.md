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
| LEVELS.DAT 2000..2015 | `LEVL` 0..15 (2304 B) | bytes 0..2119 + 2136..2304 + 18 zero bytes (a 17-byte shift); all 16 levels are byte-identical to DOS in every byte that is read (the golden hashes match: `level_golden_mac`) |
| DIGISND1.DAT 10000+n | `snd ` 5000+n, `csnd` 5000+n | `snd `: the sampled header's 8-bit samples as stored; `csnd`: u32 length + LZSS (flag 1 = literal, match `len = (b1>>4)+3`, `dist = 4096-((b1&15)<<8|b2)`), 36-byte header, signed deltas from 60. Rate 11127 Hz. Sound 15 loops (type 0x81). Effects 0..23, 38, 44..49, 51 |
| MIDISND1.DAT 10000+n | `MIDI` 4000+n | SMF as stored; 4057 = cue 56 (4056 and 4060 have no DOS cue). `Smf::remap_mac` maps the 28 Mac instruments to AdLib patches / General MIDI programs (table approved by ear), and folds notes that would sound below MIDI 28 (sampler: 24), or more than an octave under their INST's own pitch (`midi::MAC_ROOT`), up by octaves (`midi::fold_up`, shared with the sampler; applied to every Mac cue, also those with programs < 18; docs/audio.md 6.9.3) |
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
| sequence code | 23914..26316 | DOS opcodes; jump = `FF label` / `F7 label`, padded to an even address | 111 of 114 sequences do the same as DOS; only 27, 100, 111 differ (70 is a loop-unrolling artifact of the comparison). 27 has no caller; 100 has Dx 16 + 3 instead of 15, 111 Dx 12 instead of 13; the frame tables are identical, so likely retuned to the redrawn art |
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
150+i (torch flames, sword gleam, potions, sparkles); 700 -> PRINCE.DAT 700+i (swords, index pairing verified: slots 1..34 = DOS 701..734; the blade angle differs by 12.6 degrees on average at shift 0, 19..25 degrees at the other shifts); 40/50 ->
TITLE.DAT; 800/850/900/950/960 -> PV.DAT; 1200 / 2200 (dungeon / palace tiles) -> 200+i or 1200+i, the one base the DOS sets
use for record value i (`mac::tile_id`: 1200 + i for 1..=31, 75..=83, 86..=91, 101..=123, 127..=143, else 200 + i; measured: the
slots match the DOS images at both bases by size ratio 2.0); 1360 / 2360 -> 360+i. Before, every slot was stored under both bases;
`tiles::resolve` (1200 + v first) then took 1295 / 1249 for the pillar and the door post, which have no voxel model (`COLUMN_IDS`
holds 295 / 249), so they were drawn as flat boxes whose squeezed side faces stood as a thin second rod beside every pillar and post.

Hit-point markers: the Mac has no separate marker block. Its flasks sit at the DOS marker slots, so the conversion already puts
them at the DOS ids: KID.DAT 617 (block 400 slot 217, red full flask) / 618 (slot 218, the empty flask, black inside) and 751 of
GUARD / FAT / SHADOW / VIZIER (blocks 1750 / 3750 / 4750 / 5750 slot 1, a full flask: magenta, orange, grey, blue; fixed clut entries, not the guard colour entries 105+, so every plain guard's is magenta); 16 x 15 at
2x, 8 x 7.5 DOS px (DOS: 6 x 5 triangles). There is no empty guard flask, as on DOS (empty guard slots are blitted black there). The HUD
(`flow::marker`) uses the DOS rule for both sources and spaces the 8 px flasks 9 px apart instead of 7 (INFERRED: the Mac's own HUD
layout was not decoded).

Tile shapes (blocks 1200, 2200, 1360, 2360) are brought into the DOS image's frame before halving (`mac::tile_shape`), checked
side by side against every DOS image of VDUNGEON / VPALACE (contact sheets) and in all rooms of the palace levels 4, 5, 6, 10, 11, 14
and the dungeon levels 1, 7, 12; test `tile_images_match_the_dos_kind` (every image the DOS files have is the DOS size within 4 px,
apart from the listed redraws):

- Left margin: a DOS tile image carries its offset from the draw position as transparent columns on its left; the Mac trims them
  and keeps the offset as a negative header dx (the Mac draws at x - dx). Those -dx columns (2x px) are put back: spike frames
  1328..1343 (-18..-14), the dungeon torch holder 346 (-21: the rod at x 15 as on DOS, not 10 px left of its flame), door post pieces
  248 / 285 (-36 / -50), the lattice lip 1202 (-17), the palace pillar 295 (-9), the gate pieces 256..267 (-4), the palace speckle
  strips 363..365, 367, 369, 373, 376 (-15..-5). A positive dx (exit frames 237 / 238 / 240, 1 to 6 px; columns 289 / 295 of the
  dungeon, 1 to 3 px) would need a crop and is ignored, and so is the exit door 233 (dx -11 / -9), which room.rs centres in the doorway.
- Big palace pillar 1288 / 1291: both shafts are the same at the DOS size (x 6..17, axis 12, also at 2x: 13..34), but the top piece's
  capital slants to the image's left edge in its first 5 rows (DOS: from x 2), and `items::column_model` made every column whose top-left
  pixel is set a square block (meant for the dungeon pillar 295). The top piece stood as a block, 1 px wider and square, on the round
  bottom piece: a step at the join and its lit side face as a light speck in enhanced mode. A block now also needs most rows to reach the
  left edge; the DOS images take the same branch as before (only the dungeon 295 is a block).
- Palace 244 / 245 (the lattice strip the original draws right of a floor, 20 px up, `tiles::back_decor`): on the Mac each is the strip
  and, after a gap, the floor's sloped right piece (64 x 87 / 64 x 95, anchored at the floor line); drawn by the DOS rule the floor piece
  hung under the strip as a red triangle on the back wall. Only the rows above the first empty one are kept (`strip_only`: 32 x 10 /
  32 x 18 DOS px). 245 is the band (20 rows at 2x) with a point of 8 rows above and below it, 244 only the band; the images are bottom-anchored,
  so 244 gets 8 empty rows under its band (`tile_shape`, 32 x 14) and both bands end 4 px above the image bottom: the pointed middle piece's
  ornament rows continue the side pieces' (before, its band sat 4 px higher). The Mac draws its strips about 10 px higher than DOS (by its dy); the DOS height is kept.
- Torch holder 346 of the palace: the Mac's lattice strip behind the rod is solid (black and dark blue across the whole width), the
  DOS one dithered. The voxel holder (`items::holder_rod`) clears the strip's colours in rows opaque across the width, so the rod is
  revolved alone instead of a 32 px disc (a dark box over the holder); like the DOS voxel holder, the strip is not drawn there. The flat
  holder draws the whole image as before. The DOS image has no such row and comes back unchanged.
- Kept as Mac art (same thing, other drawing): the dungeon exit's frame and lintel (brick posts, a skull with a sign over the door,
  238 / 240), the black arch openings and balcony skies (1203..1206, 1210 / 1212) where DOS has a blue dither, the solid band pieces
  324 / 325 / 345 and the band ends at the right edge of 239, 247, 1212, 1280, 1287 (DOS: a few dithered dots), the chomper's open
  frames 1303..1305 (lower jaw only, the upper teeth are 1311..1313 on both), the red blood 1314..1323 and the dark stairs panel 299
  (neither drawn by the remake), 284 (unused).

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
- Princess chamber (`cutscene::mac_chamber`): the wall, arcade, pier and floor pieces and the voxel and flat columns cut from PV 951 at
  640 x 400 (rects in DOS px), and every cutscene sprite material (`cutscene::material`: actors, hourglass, sand, sprite flames).

Voxels from the 2x pixels (`decode_native`): the figures (`kid::voxel_for`: kid, guards, shadow, swords), the potion bottles, bubbles,
floor sword and torch flames (items.rs). `VoxelModel::character_k / from_image_k(.., k)` build the same body in voxels of 1/k DOS px
(every profile length in DOS px - cap, soft clamp, region cap, recess, back cap - is multiplied by k), `mesh_k(.., k)` divides the
positions by k and counts the rear darkening in DOS px, so the mesh is in DOS-px units and every transform, anchor, light position
(`flame_at`, `bubble_at`: centroid / k) and `Model.w / h` (DOS size, rounded up) stays as for a 1x model; the ledge poses
(`hang_of` rows, `hand_back_k`, `ramp_back_k`) count rows and voxels in 1/k px. The front projection is still exactly the 2x image
(test `mac_voxel_figure_is_built_from_the_2x_art`, which prints the vertex counts: the prince's mesh (smooth normals) goes from
6421 to 26087 vertices on average over 55 sampled images, about 4x; no frame-time change in enhanced mode, POP_BENCH 900 frames,
level 1, voxel figures, 1280 x 720: 5.68..5.70 ms before, 5.67 after). The DOS art has scale 1 and takes the old path unchanged
(`kf` = 1.0; a PC-data screenshot before / after differs by at most 2/255 per channel, the same dither noise as two runs of the
old exe, which differ by up to 26).
Anchors of odd-size 2x images: the 2x image starts at the DOS image's top-left (`mac::halve` rounds the size up), so an image of
odd native height is half a DOS px short at the bottom. The figures and swords (flat and voxel) hang from the top of their DOS-size
box (`kid::render`: centre y = anchor + logic height - height / 2, f32; before they stood on the bottom and sat half a px low);
item models are lifted by `ceil(h / k) - h / k` (`items::hang_from_top`). The horizontal anchor was already the edge, mirrored or not.
Still at the DOS size: the skeleton pile (it is composed with the 1x floor tiles), the voxel objects and columns (spikes, gate,
chomper, torch holder, exit door, debris, columns), the DOS chamber's bed (its carpet is completed in DOS pixels) and the minimap (a
half-size thumbnail of the room: 2x art would only change its box filter, not add detail). Measured on level 1 / 4 in enhanced
mode with sprites (POP_BENCH 900 frames, RTX 3090, 1280 x 720): 5.70 / 7.10 ms before, 5.71..5.74 / 7.09..7.11 ms after. 
Guard colours: the Mac copies clut 3000 + c for the level's guard-colour byte c (0..7, no subtraction; cluts 3000..3007 are preloaded;
`CopyPalette(src, dst, 105, 105, 13)`, found by disassembly). PRINCE.DAT resource 10 holds the 7 whole palettes of colours 1..7
(`Mac::guard_colours`), each clut 2000 with the 13 entries of clut 3000 + c at index 105 (slice c - 1, as the DOS slices); colour 0 is the
default palette. Colour 0 for the fat guard and Jaffar is not traced. Test `guard_colour_c_uses_clut_3000_plus_c`.

## Limits of the prototype

- The voxel objects and columns, the skeleton pile and the minimap use the halved art (see "Graphics"). The voxel figures, potions,
  floor sword and flames use the 2x art with four times the voxels.
- The Mac art is redrawn, not traced: offsets and sizes differ from DOS by a pixel or two; the DOS draw positions (frame
  table, tile layout code) are used as they are, so some tiles and sprites sit slightly off.
- Missing on the Mac (no equivalent, the app falls back or leaves it out): the AdLib instrument bank (PRINCE.DAT 1: with
  a DOS copy found as well (POP_DATA, Original_data, data_path) the "adlib" and "synth" sets play the Mac MIDI through it;
  Mac only: no OPL music, the Mac sampler plays the music instead: the "mac" set "Mac samples", and "adlib" / "synth" fall back to it; the "soundfont" set plays it too), PC-speaker sounds (IBM_SND1/2), the DOS
  tile images without a Mac slot (dungeon 232, 234, 350, 351, 371..377; palace 232, 234, 350, 351. 232, 350 and 351 are unreferenced in DOS too; 371..377 are the dungeon's wall joint and crack marks, never drawn on the Mac: none are needed, the Mac's wall faces
  364..370 (64 x 120 at 2x) are drawn as whole stone walls, three staggered courses with their vertical joints and the stones' cracks and
  pits painted in, where the DOS faces are plain courses without vertical joints that `dungeon_wall_marks` completes per tile (contact
  sheet and level 1 screenshots compared); DOS joints on top would double the Mac's; 234 is the exit door's bottom slice, see the next point), PV.DAT 980/981,
  PRINCE.DAT 2, the cutscene palettes as separate resources (all Mac art uses clut 2000), the BW and LC packs (only COLOR
  is converted).
- Exit door: on the Mac tile image 233 is the whole door (32 x 54 dungeon, 35 x 55 palace) and 234 does not exist, so `room.rs` / `items.rs`
  draw it as one panel raised by the modifier (0..43 DOS px, as the DOS slice stack), cut off under the lintel's band (`tiles::exit_top`),
  one cut box per modifier for the flat style (`door_cube`), one voxel plate per modifier for the voxel style (`MAC_PANELS`). The lintel
  (238 / 240) is drawn in both styles; the Mac lintels are 20 rows (DOS 13) whose bottom 7 are open doorway (only the posts), so the cut
  is the frame top (47 px, `EXIT_FRAME_H`) plus the lintel's bottom rows that are transparent at the doorway's first column: 54 px in
  both sets. Cut at 47 the closed door ended 7 px under the band (a dark gap in both styles) and the open door's last rows hung as a
  loose strip in the gap. The DOS path is unchanged (its slice stack is not cut).
- Palace walls: the DOS wall pattern (brick rectangles from palette 360 indices 1..4 / 6..9 plus the speckle strips) is kept,
  but with the Mac data its colours come from the Mac's own palace wall block (VPALACE 361 = PalaceBlocks slot 1, the
  sandstone tones of at least 5 %) and strips (`tiles::mac_wall_palette`, also the minimap). The brick layout is the DOS
  one, not the Mac block's drawing.
- Title: the Mac's picture (TITLE 51, 574 x 352) is only the picture; it is drawn centred at the top of frame 41, as the
  Mac shows it. The overlays (52..55) are centred on the picture by their visible pixels; story pages keep the DOS positions.
- Princess chamber (cutscenes, the title screen's set): the Mac's picture PV 951 (Chamber1, 640 x 400, drawn at that size) is a complete painted
  room: bed with pillows and carpet, perspective floor, arcade, both front columns, the four thin columns, the far wall with its arched
  windows, the left window and two empty brass wall lamps (cups with horns at x 79/85 and 291/297, rim on line 121). The DOS 951 is only
  arcade + black wall + floor, and the remake builds the rest in 3D around DOS pixel coordinates (thin and front column cut-outs, dotted
  band, black far wall, stars, bed PV 981, palace floor slabs, torch holder). With Mac data (`cutscene::mac()`, a mounted image)
  `cutscene::mac_chamber` builds the same kind of set from the Mac picture instead (`cutscene/mac.rs`):
  - Measured on the 640 x 400 picture (DOS px = half): the floor's far edge meets the far wall on line 144.5 (picture row 289); the
    thin columns' shafts are at x 79..86, 210..217, 394..401, 522..529 (axes 41.25, 106.75, 198.75, 262.75 DOS px: 8, 5, 7, 6 px left of
    the DOS `ARCADE_COLUMNS`), capitals from line 75.5 (under the arches' springing), bases ending on line 149.5; the front shafts at
    x 120..143 and 477..500 (24 px, axes 65.75 and 244.25), capitals from line 83 (x 97..163 and 457..522), lower capitals
    113..151, rings, shaft to the screen bottom; the piers above them x 102..147 and 474..519 on lines 0..83 (the right pier is the left
    one moved 372 px); the lamps' cups at x 160..168 / 584..592 (centres 82 and 294 DOS px). The palette is one clut, so the pieces are
    told apart by colour and geometry, not by index: a column colour is brown to white (r and g both above b + 15, or white), the far
    wall is purple and black, the floor tiles pink. Per row the silhouette is the run of column colours around the axis, clamped to
    the measured half-widths per band (`THIN_BANDS`, `FRONT_BANDS`; on the floor the tiles' dark lines are left out); a row with a dark
    line across the column takes the row above's run; the front columns are labelled first (the right capital overlaps the fourth thin
    one's). Above line 75 the column colours are the arcade, the rest is the far wall behind its arches; between lines 75 and 144.5
    everything else (windows, balustrades, lamps, the pillows' tops) is the far wall; below is the floor.
  - Perspective: two rows of floor diamonds (picture rows 300 and 381, 78.5 and 134.5 px apart) put the painted horizon on line 93.6
    and the vanishing point near x 159 (DOS camera: line 100, x 163). The camera stays the DOS one (actors, hourglass, flames are placed
    with it), and every depth comes from where that camera sees the picture's floor lines (`floor_z`): far wall at `floor_z(144.5)` =
    -3.69 (DOS `CHAMBER_DEPTH` 3.8), thin columns and the arcade at `floor_z(150)` = -2.44 (DOS `ARCADE_Z` -3.3: the Mac's thin columns
    stand about 5 lines in front of the wall), front columns and piers at `floor_z(200)` = 2.6 as on DOS. The camera never moves on the set,
    so every piece lands exactly on its painted pixels; the depths matter for the occlusion of the actors, the light and the shadows.
    `cutscene::planes` holds the per-source planes (wall, thin columns, torches) and torch positions.
  - Pieces: the far wall (the picture above line 144.5, columns filled, arcade and piers cut away), the arcade (lines 0..75) and the
    piers (lines 0..83) as sheets on their planes; the floor (lines 144.5..200, the baked bed, pillows and carpet) as one strip per picture
    row at the depth of that row (`floor_strips`, the DOS bed mesh generalised); the thin and front columns from the DOS-size picture as
    voxel (revolved) or flat columns exactly like the DOS set's (`column_assets`, `room::chamber_column`), with procedural tiles as cut-outs
    of the picture on their planes. The pixels of a column are filled in the wall and floor behind it (`mac::fill`: each half of the gap
    mirrors its neighbour, so the brick pattern and the tiles go on). The Mac has no separate bed image (PV 980/981); the princess lies on
    the painted bed and the hourglass stands on the painted carpet as before. The right front column piece PV 952 is no longer used.
  - Torches: no holders (the lamps are painted); flames (voxel or PRINCE.DAT 151+ sprite), `TorchLight`s, dust and embers stand at the
    cups on the far wall's plane plus 0.05 (`MAC_TORCH_X`, `MAC_TORCH_BOTTOM`).
  - Light: the picture pieces carry an unlit and a lit material (`Painted`): classic shows them as painted, enhanced lights them (the torch
    glow on the wall, the actors' and columns' shadows on the floor, the same atmosphere grade as the rest). The columns too (voxel and
    flat; `room::chamber_column` returns the entity and its material, `mac_chamber` adds an unlit twin per material): lit in classic, they
    were darker and greyer than the painted pieces around them. The DOS set's columns stay lit.
  - Wide views (beyond the picture's 320 px): the wall, the arcade and the piers go on mirrored at the picture's edges, with mirrored thin
    and front columns in front (those within 100 px). The mirrored wall leaves out the lamps (no flameless cups; `mac::CUPS` is the cups'
    exact box, a wider one filled the right cup with the window frame beside it, a purple bar) and the left wall's window (`WINDOW`, the
    wall right of it mirrored over it; the copy showed it twice). The floor goes on per row with the painted tile period
    (`mac::tile_period`) of the picture's period next to that edge (x from 0 on the left, up to 320 on the right), so the painted lines
    go on where they end (repeating the plain part at x 252.5 put them up to 5 px off in the bottom rows); the rows above line 183.5
    (`BED_END`: the bed, the carpet's border and the left wall's dark foot reach the left edge there) go on with the edge's own pixels,
    so the bed runs out of the view as painted instead of ending in a cut, and is never mirrored.
  - Columns: cut from the picture at its own 640 x 400 (one voxel per picture px, scale k / 2), so their texture matches the pieces around
    them; the revolved columns get smooth normals (`column_assets(.., smooth)`; the DOS set keeps flat ones), so a capital shades as the
    rounded body it is instead of in terraces. The fill behind a column takes its painted outline too (`behind_column`: the label and one
    px either side), so no dark edge line is left in the wall or the floor.
  - Limits: beyond the left edge the left wall's top band is mirrored too, so it rises to a peak under the left arch at 21:9 (the wall is
    painted in perspective, a mirror cannot continue it); the bed's continuation is straight bands (the edge's pixels), not a drawn bed
    end; with flat columns a front column's 0.02 deep box shows its squeezed side face as a 1 px line (`room::chamber_column`, as before);
    the title screen draws the chamber behind the title picture (it is not seen).
- Sword blood uses palette entries 253 / 254 of the Mac palette (unused); potion bubbles take the shape of the Mac
  sparkles (any opaque pixel).
- Fork reading follows the three extents of the catalog record only (the extents overflow file is not read); enough for the
  known image.
