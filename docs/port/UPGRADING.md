# Moving the port to a new ExifTool release

The port follows one ExifTool release (`EXIFTOOL_VERSION`, today 13.72).
Most of a release comes with the regenerated dumps: the tables and their
Perl strings, the anonymous subs of the tables, the module-level data, the
Lang modules. What does not is the code: every named sub of ExifTool and
of the `exiftool` script runs as a Rust native (`define_native` in
src/modules/, `cli::define` in src/cli/), and the dumps hold no named sub.
So each sub that a release changes or adds is ported by hand, as the first
port was (PORTING.md, CLI.md); a sub added and not ported does not exist
in the port ("Undefined subroutine" where the tables call it).

In the commands below, `OLD` is the ExifTool tree the port follows now
(`~/dev/exiftool`) and `NEW` a tree of the new release. Never edit either:
make NEW a copy under `target/scratch/` (`rsync -a --exclude=.git`),
or use a clone read-only. Every perl and port run goes under
`prlimit --as=4000000000 -- timeout N` (the judge scripts do it).

## 1. Fetch the release and read its diff

```sh
git clone https://github.com/exiftool/exiftool ~/.cache/claude-work/etNEW
cd ~/.cache/claude-work/etNEW && git log --oneline -3      # "Update to 13.NN"
git diff --stat OLDSHA NEWSHA                              # the files touched
rsync -a --exclude=.git ~/.cache/claude-work/etNEW/ target/scratch/etNEW/
sh scripts/fill_release_files.sh target/scratch/etNEW 13.NN   # files the tag lacks
```

The tag can lack a file of the release (13.66 lacked Vivo.pm):
`fill_release_files.sh` takes what MANIFEST lists and the tree does not
have from the release's tarball. Dump from and judge against that tree.

`Changes` (the release notes) says what each change is for; read it first.

## 2. List the subs the release changes

From the repository's root:

```sh
python3 -I scripts/upgrade_diff.py OLD NEW          # summary
python3 -I scripts/upgrade_diff.py OLD NEW --diff   # with each sub's diff
```

For each Perl file that differs, it prints the subs whose body changed,
were added or were removed, each marked `NATIVE` or `NOT NATIVE` (an
added sub, to write as a new native and register), and the count of
changed lines outside subs (tables and module-level code: dumped).
A sub is compared from its `sub NAME` line to the first `}` in column 0,
as ExifTool writes them, so a table hunk after a sub is not attributed to
it. Also read by hand:

- the `exiftool` script's changes outside subs (its main program is
  `main::<program>` in src/cli/program.rs and options.rs: new lexicals go
  in `LEXICALS` there);
- new keys of dirInfo, tagInfo or `$$et{...}` that the changed subs read,
  and where else they are read (`grep -rn KEY NEW/lib`): a key set by a
  table's code string or by one sub may be read by another;
- new module-level `my` variables that a native sub now uses: they are in
  the dump (found through the Perl subs that use them), and a native reads
  them with `runtime::lex_hash(it, MODULE, "name")`.

## 3. Regenerate

```sh
sh scripts/dump_all.sh NEW/lib                    # data/*.pld, data/index.rs
perl scripts/gen_extra_langs.pl NEW/lib           # data/Lang_{ar,bn,hi,pt}.pld, extra_langs.rs
python3 -I scripts/gen_sub_index.py NEW/lib > src/runtime/sub_index.rs
python3 -I scripts/gen_prototypes.py NEW/lib > src/runtime/prototypes.rs
python3 -I scripts/remap_lines.py OLD NEW --write # the natives' Perl line numbers
perl scripts/dump_code_strings.pl NEW/lib > tests/data/code_strings.txt  # the tables' code strings
```

(each under `prlimit --as=4000000000 -- timeout 3000`.) The dumps of
unchanged modules come out byte for byte the same, except `ID3.pld`,
which holds two hash addresses (`HASH(0x...)`) that change on every run:
keep its old version unless ID3.pm changed. `Geolocation.pld` differs too
when NEW is at another path: it holds the path of the database it was
dumped with (`$dbInfo`, which the port sets again when it reads the
database): keep its old version unless Geolocation.pm or Geolocation.dat
changed.

`remap_lines.py` moves the `pl::at(N)` lines (and those of the few local
helpers that pass a line to it) through the diff of each Perl file, so
that perl's message locations stay right. Run it before editing the
natives (it reads OLD's subs to know which file a line belongs to). It
lists the lines whose statement the release changed: set those by hand
while porting that change. It does not see a Perl line written in a
string (`grep -rn '\.p[ml] line [0-9]' src`: one today, in
src/modules/jxl.rs, the line of Process_jbrd's call of BrotliUncompress):
move those by hand.

Commit the regenerated data on its own.

## 4. Port the native changes

For each sub of step 2, apply the change to its Rust port (a new sub: a
new native, registered in its file's `register`), line by line, with the rules of PORTING.md (faithful, same order, the `pl`
helpers, `pl::at(LINE)` with the NEW line before a statement that can
die or warn). `port_status.py NEW FILE` checks that every sub of a file
is still registered. Group the commits by module.

Then the version: `EXIFTOOL_VERSION` (src/api/mod.rs), `$version` in
src/cli/program.rs, the crate description (Cargo.toml), the doc comments
of src/lib.rs and src/cli/, the docs here, and the golden output of
`-ver -v` (`CLI_GOLDEN_UPDATE=1`, below).

## 5. Judges

All against NEW, from the repository's root, after `cargo build --release --example run_t
--bin exiftool-rs -j8`:

```sh
sh scripts/run_suite.sh NEW                 # NEW's own t/: same count or more, all pass
sh scripts/compare_images.sh NEW            # every t/images file identical
PORT_BIN=$PWD/target/release/exiftool-rs python3 -I scripts/compare_cli.py NEW
for f in scripts/cli_cases_*.txt; do        # the other case files, the same way
    CLI_CASES=$f PORT_BIN=$PWD/target/release/exiftool-rs python3 -I scripts/compare_cli.py NEW
done
EXIFTOOL_SRC=$PWD/target/scratch/etNEW PERL_CMD=scripts/full_modules/perl.sh \
    CLI_CASES=scripts/cli_cases_full_modules.txt \
    PORT_BIN=$PWD/target/release/exiftool-rs python3 -I scripts/compare_cli.py NEW
cargo test -j8 --release --no-fail-fast
python3 -I scripts/compare_corpus.py rawsamples NEW   # tests/corpus/README.md
```

`compare_cli.py` runs NEW's `exiftool` script with the host's perl.
The Docker image of the second set needs no rebuild (its Perl modules do
not depend on ExifTool); `EXIFTOOL_SRC` is the tree it mounts. The case
`-ver -v` (kind `S`) compares with the port's golden output: rewrite it
with `CLI_GOLDEN_UPDATE=1` once, and check its diff is only the version.

Notes on the judges:

- A few tests of `cargo test` (official.rs, parse_sources.rs,
  parse_testlib.rs, debug_run.rs, and api_media_write.rs,
  api_media_copy.rs and api_unchanged_write.rs, which read written files
  back with Perl) read ExifTool's tree at `$EXIFTOOL_DIR`, by default
  `../exiftool` next to the repository (tests/common/mod.rs): set it to
  NEW. Without a tree they are skipped, with a line on stderr.
- `compare_corpus.py` expects the corpus at `target/corpus/rawsamples`
  (a link to the unpacked corpus will do). Perl takes more than its hour
  on three Hasselblad 3FR files with `-j -n` (FixUTF8, quadratic on their
  large binary value: exiftool/exiftool#496), so the `-n` side times out
  on the whole corpus. Compare a hard-linked copy without them
  (`cp -al`, then `compare_corpus.py rawsamples_fast NEW`), and those
  three in text mode (`-a -u -G1 -s -n`, which escapes nothing), one by
  one.
- Known differences that do not come from a release, listed in the case
  files' headers (`-k`/`-pause`: the port has no Term::ReadKey). A case
  that differs once and not when run alone (`compare_cli.py NEW FILTER`)
  is timing, not a difference.

The Perl oracles of the root crate's tests (`tests/expected*`, which the
port's api_regression.rs reads too) come from ExifTool. Regenerate them
with NEW, with the oracles' time zone:

```sh
export TZ="CET-1CEST,M3.5.0,M10.5.0/3"
bash scripts/gen_multiset_baselines.sh NEW       # tests/expected_multi
bash scripts/gen_group_baselines.sh NEW          # tests/expected_groups
# tests/expected/*.tags: the recipe in scripts/test_iso.sh, with NEW's exiftool
```

They are deterministic: only the files whose output changed come out
different (delete the oracles they create for images that had none).
`tests/expected_values/*.vals` (first value of each tag) has no script:
edit the same files by hand from the new `.mvals`. The root crate, which
stays on the release it was made for, then has the changes as new
deltas: add them to its baselines (`tests/*_baseline.txt`) and check with
`cargo test --release --test regression` at the root.

The other tests whose expected values are ExifTool's (`api_*`,
`tests/data/expected*`) say which release they were taken from: when
NEW's output differs, take the new output from NEW's Perl (not from the
port), update the test, and list each change in the commit message.

## 13.59 to 13.60 (2026-10-28, commit 9804093)

`upgrade_diff.py` found 26 subs changed and one added, all ported:

| Perl | Sub | Change |
|---|---|---|
| exiftool | ReadStayOpen, main program | `-stay_open` on piped stdin ends at EOF (`$stayOpenStdin`, set from `-p`/`-S` on the handle) instead of polling forever |
| ExifTool.pm | ProcessBinaryData | no next-index unknown tag after a `LookAhead` tag |
| BuildTagLookup.pm | new | RawConv that calls `FindFirmVer` with a lookup counts as setting a data member |
| Canon.pm | FindFirmVer (new) | firmware version in CameraInfo (new tag FirmwareInfo, with `LookAhead`), sets CanonFirm/CanonFirmVer |
| ExifTool.pm | ProcessJPEG | `DirStart` of an in-memory JPEG; the Xiaomi HEIC "mess" (`XiaomiMess`: APP segments after a 4-byte header, after EOI, junk between segments); APP2 `XMTH` Xiaomi preview, assembled over several segments |
| Canon.pm | PrintLensID | with an RF extender in LensModel, also try without scaling (EOS R5m2), named `+ RF1.4x` |
| Exif.pm | ProcessExif | warning "First entry for DIR has an invalid format. Ignoring possibly corrupted IFD"; "(end is N but EXIF size is only M)" |
| GM.pm | Process_mrld | channel number masked with 0x0fffffff |
| Garmin.pm | ProcessFIT | developer field names made unique (`-IDX`); NaN tested numerically, other invalid values with `eq` (no `lc`) |
| Geolocation.pm | ReadDatabase | a truncated database is an error ("Error reading FILE (truncated file?)") instead of an endless loop |
| Geotag.pm | LoadTrackLog | `goto DoneFix` replaced by a `$doneFix` flag handled at the top of the loop |
| HtmlDump.pm | Print | the title is HTML-escaped |
| LigoGPS.pm | ProcessLigoGPS | a comment |
| M2TS.pm | ProcessM2TS | trailer signature `####` as well as `&&&&` |
| Nikon.pm | PrepareNikonOffsets | first tag of a list taken without its Condition; "Data too short" always warned |
| PDF.pm | ReadPDF | relaxed xref entry syntax |
| PGF.pm | ProcessPGF | nesting limited to 10 (`PGFReEntryDepth`) |
| PNG.pm | FoundPNG | `local $$et{PROCESSED} = {}` around an embedded directory |
| Protobuf.pm | ProcessProtobuf | `signed`/`unsigned` read as `undef`; the format passed to HandleTag |
| QuickTime.pm | HandleItemInfo | Xiaomi EXIF item read as JPEG APP segments (ProcessJPEG, `XiaomiMess`); `$$et{BASE}` moved to the item's data |
| QuickTime.pm | ProcessHybrid | atom may end 4 bytes before its parent |
| QuickTimeStream.pl | ProcessFreeGPS | LIGOGPSINFO at offset 116 too |
| Red.pm | ProcessR3D | directory up to 10000 bytes, tag 0x1000 type 0xad |
| WriteQuickTime.pl | WriteItemInfo | Xiaomi EXIF item rewritten by WriteJPEG; non-QuickTime errors demoted (`DemoteErrors`) |
| WriteQuickTime.pl | WriteQuickTime | `WriteLast` ordered by its value (Samsung `sefd` last); option `QuickTimeUndLang`; IText language packed properly |
| Writer.pl | DumpTrailer | output indented (`INDENT`, HexDump `Prefix`) |
| Writer.pl | WriteJPEG | the Xiaomi mess (header, APP segments after EOI, no SOS) |

The interpreter got what the new script needs: `-S` (socket), file tests
on a handle with no file name (they stat the descriptor, as perl does),
and the 2-argument open of `-` (stdin, or stdout for `>-`), which
ExifTool's Open uses for the file name `-`: `exiftool-rs -` (an image on
stdin) and `-@ -` failed with "Error opening ..." before. The corpus
also found that a logical `xor` warned about its operands ("isn't
numeric", Nikon's FileInfo Condition under the script's `$^W`): it no
longer does, as in perl.

With the dumps: the new tags and tables (Canon, DJI, Nikon, NikonCustom,
Pentax, QuickTime, XMP, FujiFilm, Garmin...), the option
`QuickTimeUndLang`, Protobuf's `%protoOnly`.

Oracles changed by 13.60 (tests/expected*): CanonRaw.cr3 has the new
FirmwareInfo (`1.0.0 34(00) at offset 0x5c1`); Olympus2.jpg's
WhiteBalanceBracket is WhiteBalanceFineTune. No other test expectation
changed.

Judges against 13.60 (target/scratch/et1360, a copy of the release):

- its suite: 114 scripts, 114 pass, 604/604 tests (13.59 had 603);
- compare_images: 194 identical, 0 different;
- compare_cli: cli_cases 171/171, options 190/192, program 121/121,
  subs_a 84/86, subs_b 80/80, get_image_info 103/103, set_image_info
  69/69, full modules 30/30. The 4 differences are the known `-k` and
  `-pause` prompts (Term::ReadKey). A `-diff` case of subs_a differed
  once in a full run and never alone or in a rerun (file times);
- cargo test --release: all pass (215, with the new facade test);
- rawsamples: 455 files identical in both modes (print and `-n`); the
  three Hasselblad 3FR files identical in print mode and in `-n` text
  mode (Perl's `-j -n` on them was stopped after an hour).

## 13.60 to 13.64 (2026-11-16, ExifTool commit 3d7a0538)

Four releases at once (13.61 to 13.64). `upgrade_diff.py` found 35 subs
changed or added, all ported:

| Perl | Sub | Change |
|---|---|---|
| ExifTool.pm | SetByteOrder | returns the previous byte order instead of 1 (callers drop their `GetByteOrder()`: CanonVRD WrapDR4, MIE ProcessMIEGroup/WriteMIEGroup, QuickTime IdentifyTrailers, ProcessFreeGPS) |
| ExifTool.pm | HandleTag | `MakeTagInfo => 2` adds an Unknown tag only with Verbose or Unknown; underlines between lower and upper case removed from made names |
| ExifTool.pm | ProcessJPEG | "Invalid JUMBF sequence number" above 10000; the numbering warning says "start from 1, not 0" |
| BuildTagLookup.pm | new | optional name/description 1:1 check (`$checkNameDesc`); no Mask warning for a tag with a ValueConv |
| Canon.pm | AFTrackingHistory, AFTrackingHistory128 (new) | decode the AF tracking record rings of the R1/R5m2/R6m3/R8m2 and of the 128-byte bodies |
| FLIF.pm | GetVarInt | at most 10 bytes (hang on a corrupt file, github #500) |
| GIF.pm | ProcessGIF | a Deletable extension (C2PA) is deleted with its group |
| GoPro.pm | ProcessGoPro | "Invalid GoPro record count" above 100000000 |
| Jpeg2000.pm | ProcessJXLCodestream, ProcessJXL | a dirInfo and the new JXL table (HandleTag); decodes Orientation |
| M2TS.pm | ProcessM2TS | new sync byte search over the first 4 packets (github #420) |
| Mini.pm (new) | GetBits, SetBits, Inflate, Deflate, Process_mini, Write_mini | read/write the mif3 SlimHEIF 'mini' box, compressed EXIF and XMP |
| QuickTime.pm | ProcessMOV | Insta360 X6 fullbox hack; mif3/msf3 ftyp (CompatibleBrand in MinorVersion); no seek check after an empty atom (github #482); 'inst' atom that looks like an Insta360 trailer |
| QuickTimeStream.pl | ParseTag | "Maximum sample count exceeded" above 100000000 samples |
| RIFF.pm | ProcessChunks | stops at a null tag (70Mai) |
| WriteExif.pl | ValidateImageData | "Invalid SamplesPerPixel" above 1000 |
| WriteExif.pl | WriteExif | ExifIFD written before SubIFD in ARW/ARQ/SR2 (github #465) |
| WriteIPTC.pl | WriteIPTC | IPTC in IFD0 padded to 4 bytes before its digest |
| WritePhotoshop.pl | WritePhotoshop | a resource is a subdirectory only with a SubDirectory |
| WriteQuickTime.pl | WriteItemInfo | Xiaomi EXIF recreated in the usual format when EXIF or IFD0 is deleted (github #485) |
| WriteQuickTime.pl | WriteMOV | MIF3 (msf3: "Can't currently write msf3 files"), EXIF preferred |
| WriteQuickTime.pl | WriteQuickTime | Insta360 X6 fullbox and empty 'ilst'; 'inst' trailer; no "No media data" for MIF3 |
| Writer.pl | WriteDirectory | NewIPTCDigest computed (and IFD0 padding) when IPTC is written as a block |
| XMP.pm | FixUTF8 | linear rebuild instead of substr replacements (github #496) |

Outside ExifTool's subs:

- Compress::Zlib (src/modules/zlib.rs): `deflate` and `inflate` take a
  reference to the data as well, as Compress::Raw::Zlib's deRef does
  (Mini.pm's Deflate passes `$$block{DataPt}`).
- The dump loader (src/runtime/pld.rs): a package hash or array that a
  module loaded earlier already refers to gets the contents of the
  storage the new module binds it to. Mini.pm refers to
  `\%Image::ExifTool::Exif::orientation` without loading Exif.pm; when
  Exif.pm came later, its `%orientation` was bound to another hash and
  Mini's Orientation printed "Unknown (1)" (t/Mini.t, test 2).

With the dumps: the new tags (Canon, DJI, FujiFilm, Nikon, Olympus,
Pentax, Red, QuickTime 70Mai, Jpeg2000 JXL), the MIF3 and MSF3 file
types, the `Mini` write group, and `arg_files/audio2itemlist.args` in
ExifTool's tree.

Oracles changed by 13.64 (tests/expected*): JXL.jxl and JXL2.jxl have
Orientation; Red.r3d has the new Red tags (FocusDistance is `inf`);
Mini.avif is new in tests/images.

Judges against 13.64:

- its suite: 115 scripts, 115 pass, 608/608 tests (13.60 had 114 and
  604; the new one is t/Mini.t);
- compare_images: 195 identical, 0 different;
- compare_cli: cli_cases 171/171, options 192/192, program 121/121,
  subs_a 86/86, subs_b 80/80, get_image_info 103/103, set_image_info
  69/69, full modules 55/55. The `-diff ... -lang de` case of subs_a
  differed once in the full run and not alone (file times, as before);
- rawsamples: 458 files, the same in both modes (print and `-n`) but for
  System:FileCreateDate, which the host's Perl cannot read (no
  File::StatX) and the port reads natively. 13.61 made FixUTF8 linear,
  so Perl's `-j -n` on the three Hasselblad 3FR files no longer times
  out: the whole corpus runs in one pass.

## 13.64 to 13.66 (2026-12-06, ExifTool commit 6585aa94)

Two releases at once (13.65 and 13.66). `upgrade_diff.py` found 18 subs
changed or added, all ported:

| Perl | Sub | Change |
|---|---|---|
| exiftool | (main) | `-o-`/`-out-`: `$noCopy`, the output file is created only if something changed |
| exiftool | SetImageInfo | with `$noCopy`, an unchanged file is not copied (temporary file erased, counted as unchanged) |
| exiftool | FilterArgfileLine | `#[CSTR]` lines un-escape only the common C escapes; any other escaped character stands for itself (github #530) |
| ExifTool.pm | Error | a demoted error is warned as `[error] MSG` |
| ExifTool.pm | ProcessJPEG | end of file ends the scan unless a marker was read (Xiaomi HEIC, github #525) |
| BuildTagLookup.pm | new | Min/Max and IMAPB checks (MISB tags) |
| Geotag.pm | LoadTrackLog | 70Mai `.txt` track logs; the new Google JSON format goes to the next line after its rewind |
| M2TS.pm | ParsePID | stream type 6 as well as 0x15, MISB with or without the 5-byte header, "Use the ExtractEmbedded option" warning |
| M2TS.pm | ProcessM2TS | a stream with a 'KLVA' descriptor is parsed; ES Descriptor verbose line through `%s` |
| MISB.pm | GetFloat16, ReadBEROID, ReadIMAPB (new) | half floats, BER-OID tag IDs and values (`$_[1]` updated with the flag), ST1201 IMAPB values |
| MISB.pm | ProcessKLV | BER-OID tag IDs, signed/float/IMAPB/BER-OID/float16 formats, Min/Max scaling, `Extra` in verbose mode, `$$et{FoundKLV}`; binary values referenced through a copy |
| MISB.pm | ParseMISB | optional start offset, records through HandleTag, `SetGroup1` (Segment, Amend), local-set test for unknown keys (github #478, #479, #538) |
| QuickTimeStream.pl | Process_text | Nextbase DateTimeStamp day from `$3` (github #521) |
| WriteQuickTime.pl | WriteQuickTime | the new data of a subdirectory is dropped on a demoted error |
| Writer.pl | Rationalize | a leading `+` on a fraction |
| Writer.pl | WriteBinaryData | a subdirectory's Start checked against the directory length (github #523) |
| XMP.pm | ConvertRational | a leading `+` on a rational (SF 72cc22184e) |

With the dumps: the new MISB tables (ST0601.19 UAS Datalink and its
sets), Sony, Canon (CR3 CMP1 tags), FujiFilm, ICC_Profile and Red tags,
Photoshop ClippingPathInfo, DNG EmbeddedJXL, QuickTime UUID-Vivo (kept
last when writing, through the existing `WriteLast`) and `©mdt`.

ExifTool's git tree and its release differ for 13.66: the release
(Image-ExifTool-13.66.tar.gz) has lib/Image/ExifTool/Vivo.pm, the table
UUID-Vivo refers to, and the tag 13.66 of the repository does not (its
MANIFEST lists it). The dumps come from the release's lib, and the judges
ran against the release's tree (with the git tree, Perl prints "Can't
find table Image::ExifTool::Vivo::Main" for every tag list and `-list`
cases differ on that stderr only). Nothing else in lib or t differs but
t/ExifTool_36.out, which only git has (a leftover no test reads).
The CI fetches the tag's archive from GitHub as before, then
`scripts/fill_release_files.sh` adds what MANIFEST lists and the tree
lacks, from the release's tarball on SourceForge (nothing for a release
whose tag is complete).

New CLI cases: `-o-`/`-out-` (cli_cases_set_image_info.txt) and an
argfile of `#[CSTR]` lines (cli_cases_options.txt, `cstr.args` written
by compare_cli.py).

Oracles changed by 13.66 (tests/expected*): CanonRaw.cr3 has the CMP1
tags (CFALayout, CMP1Version, EncodingType, ImageDimensions, NumPlanes,
StoredBitDepth, TileHeight, TileWidth, WaveletLevels); MISB.ts and
MISB2.ts are new in tests/images.

Judges against the 13.66 release:

- its suite: 116 scripts, 116 pass, 611/611 tests (13.64 had 115 and
  608; the new one is t/MISB.t, and t/XMP.t has a test more);
- compare_images: 197 identical, 0 different;
- compare_cli: cli_cases 171/171, options 193/193, program 121/121,
  subs_a 86/86, subs_b 80/80, get_image_info 103/103, set_image_info
  73/73, full modules 55/55;
- `cargo test`: 241 passed, 0 failed (1 ignored);
- parity: read 202/202 files identical, 0 deltas; write 469 cases, 0
  failing, 432 ISO;
- rawsamples: 458 files, the same in both modes but for
  System:FileCreateDate (no File::StatX for the host's Perl), as with
  13.64.

## 13.66 to 13.71 (2026-12-26, ExifTool tag 13.71)

Five releases at once (13.67 to 13.71; 13.68 is a production release and a
security update). `upgrade_diff.py` found 64 subs changed, added or removed,
all ported:

| Perl | Sub | Change |
|---|---|---|
| exiftool | ScanDir | 4th argument, a lookup of the directories done (device:inode): "Skipping directory cycle" |
| ExifTool.pm | DoProcessTIFF | no "TIFF" directory line in verbose mode when writing |
| ExifTool.pm | DoneExtract | a `-userParam NAME#` tag takes the case of an existing tag's name |
| ExifTool.pm | Exists | a dangling link exists when writing |
| ExifTool.pm | GetValue | structure field (tagInfo ref) handled first; tag name looked up with `lc`, not a pattern; source values read for a Composite tag only (`IsComposite`), references skipped |
| ExifTool.pm | ProcessBinaryData | verbose: `, offset 0x...` when the value offset is not the tag ID |
| ExifTool.pm | ProcessJPEG | Xiaomi: `$marker` tested only when defined |
| 7Z.pm | ReadFilesInfo | "Too many files in archive" above 100000; external attributes no longer die |
| APP12.pm | ProcessDucky | verbose directory line |
| Canon.pm | SetupVignettingCorr, ProcessVignettingCorr, WriteVignettingCorr (new) | lens correction curves of tag 0x4015: sets the Hook, Format and RawConv of the variable tags from the packet's layout |
| Canon.pm | PrintLensID, ProcessCMT3 | spacing, a comment |
| EXE.pm | ProcessEXE | with a REPRO debug entry (type 16), timestamps in hex outside the Time group (`ImageTypeRepro`) |
| FujiFilm.pm, SigmaRaw.pm | WriteRAF, WriteX3F | `$$et{PATH}[0]` is JPEG while the embedded JPEG is written (github #546) |
| Geolocation.pm | ReadDatabase | lists emptied before reading; default feature codes for a database without any |
| Jpeg2000.pm | BrotliCompress, BrotliUncompress (new; BrotliWarn removed) | the Brotli calls in one place; without the modules, a jbrd payload is written, and any stored stream read, uncompressed |
| Jpeg2000.pm | GetBits, ProcessJXL, ProcessJXLCodestream | removed (JXL.pm) |
| Jpeg2000.pm | CreateNewBoxes | nothing to create when there is a jbrd box |
| Jpeg2000.pm | ProcessJpeg2000Box | writes from memory when `IsWriting` (C2PA in a TIFF, github #542); jbrd: Exif/xml deferred to Finish_jbrd, "Out-of-place" warning, "JXL structural problem"; unchanged directories are copied; "Unexpected top-level 'colr' box"; "Error processing" instead of "Unrecognized" |
| Jpeg2000.pm | ProcessBrotli | through BrotliUncompress/BrotliCompress; returns 0 on error; undef when nothing changed; "Uncompressed Brotli" |
| Jpeg2000.pm | ProcessJP2 | with a jbrd box, the write directories of a JPEG, without ICC_Profile |
| JXL.pm (new) | ProcessJXL, ProcessJXLCodestream | moved from Jpeg2000.pm; ProcessJXL scans ahead for a 'jbrd' box before the main image (`$$et{jbrdInfo}`); the codestream is read with GetBits/GetSel4, and has a VerboseDir |
| JXL.pm (new) | GetBits, SetBits, SkipBits, GetSel4, SetSel4, CopyBits | bitstreams, least-significant bit first, with the 4-choice selectors of JPEG XL |
| JXL.pm (new) | Process_jbrd | reads the 'jbrd' box: markers, APP/COM segments, intermarker and tail data (Brotli payload); new tag JPEGReconstructionData |
| JXL.pm (new) | Finish_jbrd | rebuilds the JPEG from the Exif/xml/brob boxes and the jbrd segments, and reads it (ProcessJPEG) or edits it (WriteJPEG); deletes the jbrd box with `-JPEGReconstructionData=`, keeping EXIF, XMP and ICC |
| JXL.pm (new) | Write_jbrd, WriteMetaBoxes | write the new jbrd box and the Exif/xml boxes, Brotli-compressed or not |
| LNK.pm | ProcessItemID | "Bad 0xbeef extension length)" under 8 bytes |
| M2TS.pm | ParsePID | more packets are read when no MPEG audio/video header is found (cpan #101580) |
| M2TS.pm | ProcessM2TS | comments |
| Microsoft.pm | ReadXtraValue | stops at a negative length |
| Mini.pm | GetBits, SetBits | comments |
| PLIST.pm | ExtractObject | "Deep recursion in PLIST" above 100 levels (`local $$plistInfo{Depth}`) |
| Photoshop.pm | ProcessAnnotations (new) | Photoshop Notes (SF 850354b635) |
| Photoshop.pm | ReadResource (new) | resource header: byte order from the signature, 8-byte size for `8B64` |
| Photoshop.pm | ProcessLayersAndMask, ProcessLayers, ProcessDocumentData | use ReadResource; the first looks for the `Anno` block after the global layer mask |
| QuickTime.pm | ParseAlternatives (new) | `altr` box, in verbose mode |
| QuickTime.pm | ParseItemLocation | verbose field sizes and `idx=`; a single extent when the length size is 0 |
| QuickTime.pm | IdentifyTrailers | stops at a trailer of length 0 (endless loop) |
| Rawzor.pm | ProcessRWZ | original file size limited to 200000000; stricter check of the metadata header |
| Real.pm | ProcessRealMeta | stops at an entry under 28 bytes |
| WriteQuickTime.pl | GroupIDs (new) | IDs used in the `grpl` box |
| WriteQuickTime.pl | WriteItemInfo | new item IDs avoid the groups' IDs (github #543); "Item ID too large for iref or iloc"; iloc length written on 4 bytes only when it is 4 |
| WriteXMP.pl | WriteXMP | XMP outside its standard path (`%stdPath`, now a package variable) not edited with `StrictXMP`, else a warning (github #541) |
| Writer.pl | AddUserDefinedTags | sets `IsComposite` on Composite tags |
| Writer.pl | RemoveNewValuesForGroup | keeps a tag with `KeepWhenDeleteAll` (set by JXL.pm) |
| Writer.pl | WriteDirectory | fixed indent of "[nothing changed in ...]" |
| Writer.pl | WriteJPEG | Xiaomi: goes on after EOI without writing extra data (github #572) |

With the dumps: Hasselblad.pm (maker notes; 3FR is now writable),
XMP-dcterms and crs AILook, the `StrictXMP` option, new Nikon, Canon,
CanonCustom, Panasonic, FujiFilm, Minolta and Sony tags.

One difference is meant: a jbrd box whose end marker is lost (one flipped
bit) sends Perl 13.71 into an endless loop that takes all the memory. The
port stops there, with the module's own "Error parsing jbrd bitstream".

Outside ExifTool's subs, found by the new cases and older than this release:

- `SetNewValue`: the value set by a tag's DelCheck was dropped
  (`-PreviewImage=` printed "Deleting" instead of "Writing");
- `CanonEvInv` and `PentaxEvInv` warn of a value that is not a number;
- IO::Uncompress::Brotli ignores what follows the end of the stream.

New CLI cases: 95 (JPEG XL, 3FR, Photoshop notes, StrictXMP, dcterms,
`-v2` offsets, directory loops...). `compare_cli.py` gives every case a
`more/` folder, from scripts/cli_fixtures/ (docs/port/CLI.md).

Oracles changed by 13.71 (tests/expected*): Canon1DmkIII.jpg
(UsableShootingModes in letters), OOXML.docx (CreatedType and ModifiedType
are new, its dates are in XMP-dcterms), SonyILCE9.arw (Shutter is now
ShutterType); Hasselblad.jpg, JXL3.jxl, JXL4.jxl and QuickTime.avif are new
in tests/images.

Judges against the 13.71 release:

- its suite: 117 scripts, 117 pass, 618/618 tests (13.66 had 116 and 611;
  the new one is t/Hasselblad.t);
- compare_images: 201 identical, 0 different;
- compare_cli: cli_cases 212/212, options 201/201, program 121/121,
  subs_a 86/86, subs_b 80/80, get_image_info 123/123, set_image_info
  99/99, full modules 55/55;
- `cargo test`: 246 passed, 0 failed (1 ignored);
- not run: rawsamples and the parity report. No real 3FR file and no photo
  of a Canon R camera with lens correction curves were at hand: these two
  were judged on made files.

## 13.71 to 13.72 (2027-01-02, ExifTool tag 13.72)

One release. `upgrade_diff.py` found 22 subs changed or added, all ported:

| Perl | Sub | Change |
|---|---|---|
| exiftool | GetImageInfo | `TRUST_PIPE` is deleted before each file |
| exiftool | SetImageInfo | a `-csv` or `-json` database sets neither SymLink nor HardLink (`%dangerous`, on the tag name alone: with SourceFile, FileName and Directory) |
| ExifTool.pm | Error | not demoted to a warning with the `StrictWrite` option; a demoted error is remembered (`ErrorWasDemoted`) |
| ExifTool.pm | MakeDescription | a capital on each word after the first |
| BuildTagLookup.pm | WriteTagLookup | hardlink and symlink among the names that must not be duplicated |
| EXE.pm | ProcessELF (new) | the ELF header (read by ProcessEXE before), then the section headers, for the UAPI.8 notes of `.note.package` (owner `FDO`, type 0xcafe1a7e), github #557 |
| EXE.pm | ProcessUAPI8 (new) | the JSON of a note, through ProcessJSON; "UAPI.8 JSON format error" |
| EXE.pm | ProcessEXE | calls ProcessELF; "Error processing ELF metadata" |
| EXE.pm | ProcessPEDict | the `.pkgnote` section of a PE file |
| Geotag.pm | LoadTrackLog | a comment |
| JXL.pm | GetBits, SetBits | shift by a positive count only (Perl before 5.24) |
| JXL.pm | Process_jbrd | stops at a bitstream error (github #574); the component IDs skipped in one SkipBits |
| PLIST.pm | FoundTag | a key named as a special key of the tag tables (`%specialTags`) is not looked up in the table |
| PLIST.pm | ExtractObject, ProcessBinaryPLIST | "Too many objects in PLIST" above 1000000 (`NumObjects`) |
| QuickTime.pm | ProcessKeys | only `com.apple.quicktime.` is removed from a Keys ID (`com.` before); `Com` removed from the name made for an unknown one |
| WriteExif.pl | WriteExif | "Error reading OtherImageStart data" is minor in a JPEG (github #579) |
| Writer.pl | SetNewValue | `WrProtect` option, set too by a wildcard in the tag name: a `WriteOnly` tag without protection is "write-only and unsafe" (4) |
| Writer.pl | SetNewValuesFromFile | asks for `WrProtect` when it copies all tags, or by wildcard into the same name |
| Writer.pl | WriteInfo | "Nothing written due to metadata errors", and 0, when a demoted error left the file unchanged (github #580) |
| XMP.pm | FoundXMP | a namespace prefix named as a special key is not looked up in the table; the group names of an ExifTool RDF/XML namespace keep letters, digits, `-` and `_` only |

With the dumps: the UAPI8 table of EXE.pm, the `StrictWrite` option, the
`WriteOnly` flag of the Extra tags, new Nikon tables and tags (github
#578) and NikonCustom settings, Samsung LogVideoVersion, the Keys tags
XiaomiExifInfo, AndroidTimeZone and LogVideoInfo, version 2 sound
descriptions in QuickTime.pm, `%fullKeysID` in WriteQuickTime.pl, the
offset of Hasselblad FocusMode.

The difference of 13.71 is gone: Perl 13.72 stops at a jbrd box whose end
marker is lost with the condition the port had (github #574, reported
from here), so a case compares the two on such a file (jbrd_noend.jxl).

Outside ExifTool's subs:

- the line of a warning written in a string (src/modules/jxl.rs, "substr
  outside of string" passed on for BrotliUncompress), which
  `remap_lines.py` does not move, was set by hand (step 3);
- found by a new case and older than this release, not changed: `-z` on
  a real `.gz` or `.bz2` file ends with "pipes are not supported" (the
  interpreter opens no pipe), where Perl reads it through gzip or bzip2.
  No case holds it.

New CLI cases: 79, in cli_cases.txt (ELF and PE package notes, PLIST and
XMP special keys, Keys IDs, `-csv`/`-json` databases with link columns,
write-only tags through wildcards and copies, demoted errors and
StrictWrite, with the files that follow one in the same command,
OtherImageStart, the jbrd box without its end, `-listx` of the tables
that changed), with 17 files made for them in scripts/cli_fixtures/.

Oracles changed by 13.72 (tests/expected*): Hasselblad.jpg (FocusMode is
AF-S; it was "Unknown (1)", read one byte too early). t/images is
unchanged.

Judges against the 13.72 release:

- its suite: 117 scripts, 117 pass, 618/618 tests (as 13.71: no new
  script; Hasselblad_2.out and ZIP_5.out changed);
- compare_images: 201 identical, 0 different;
- compare_cli: cli_cases 291/291, options 201/201, program 121/121,
  subs_a 86/86, subs_b 80/80, get_image_info 123/123, set_image_info
  99/99, full modules 55/55;
- `cargo test`: 249 passed, 0 failed (1 ignored);
- rawsamples: 455 files without the three 3FR files, the same in both
  modes (the port run without File::StatX, `EXIFTOOL_WITHOUT`, as the
  host's Perl has none); the three 3FR files the same in text mode, with
  and without `-n`. The corpus was read through links;
- the UAPI.8 notes, on real files too: the 123 programs and libraries of
  the host (Ubuntu 24.04) that hold one, the same with `-a -u -G1 -s`;
- the parity auditor (`parity --exiftool-path NEW`): 206/206 files the
  same in reading, 484 write cases, none failing;
- no photo of a recent Nikon and no Samsung or Xiaomi video were at
  hand: the Keys tags were judged on a made file, the new Nikon tables
  by `-listx` alone.
