//! Image::ExifTool::JXL (Image/ExifTool/JXL.pm), ported sub by sub (see docs/port/PORTING.md).
//!
//! Read/write JPEG XL meta information: the codestream, the container
//! (through Jpeg2000.pm's boxes) and the 'jbrd' box (JPEG Bitstream
//! Reconstruction Data).

use std::collections::HashMap;

use crate::interp::eval::ER;
use crate::interp::{Interp, Want};
use crate::modules::jpeg2000::{call, cat, inc_changed, m, read, read_eq, seek, write};
use crate::modules::random_access::cell;
use crate::perl::Value;
use crate::pl::{self, arg, n, re, ret};

const MODULE: &str = "Image::ExifTool::JXL";

/// A Bits object (Pos, DataPt, Error): the contents of the Perl hash while a
/// native works on it.
#[derive(Default)]
pub(super) struct Bits {
    pub(super) pos: i64,
    pub(super) data: Vec<u8>,
    pub(super) error: bool,
}

/// `VAL << N` (a negative count shifts right, as perl's).
fn shl(val: u64, n: i64) -> u64 {
    if n < 0 {
        val >> -n
    } else {
        val << n
    }
}

impl Bits {
    /// `{ Pos => POS, DataPt => \DATA }`
    pub(super) fn new(pos: i64, data: Vec<u8>) -> Bits {
        Bits { pos, data, error: false }
    }

    /// The Rust copy of a Perl Bits object.
    fn load(bits: &Value) -> ER<Bits> {
        Ok(Bits { pos: bits.get("Pos").to_i64(), data: pl::sderef(&bits.get("DataPt"))?.to_bytes().to_vec(), error: bits.get("Error").truthy() })
    }

    /// Set the members of the Perl object that a sub changes.
    fn store(self, bits: &Value, data: bool) -> ER<()> {
        bits.set("Pos", n(self.pos));
        if self.error {
            bits.set("Error", n(1));
        }
        if data {
            pl::set_deref(&bits.get("DataPt"), Value::bytes(self.data))?;
        }
        Ok(())
    }

    /// GetBits
    pub(super) fn get(&mut self, mut num: i64) -> i64 {
        if num == 0 {
            return 0;
        }
        let end = (self.pos + num - 1) / 8; // end byte
        if end >= self.data.len() as i64 {
            self.pos += num;
            self.error = true;
            return 0;
        }
        let mut i = (self.pos / 8) as usize; // index to current byte in data block
        let mut b = self.pos - i as i64 * 8; // position of current bit (0=lsb, 7=msb)
        self.pos += num;
        let mut byte = self.data[i] as u64;
        let (mut val, mut j) = (0u64, 0i64);
        loop {
            let mut nb = num;
            if nb + b > 8 {
                nb = 8 - b; // limit to num bits available in this byte
            }
            num -= nb;
            let mask = (0xff << b) & (0xff >> (8 - b - nb));
            val |= shl(byte & mask, j - b);
            if num == 0 {
                break;
            }
            j += nb; // number of bits written
            i += 1;
            byte = self.data[i] as u64; // step to next byte
            b = 0;
        }
        val as i64
    }

    /// SetBits
    pub(super) fn set(&mut self, mut num: i64, val: i64) -> bool {
        if val >= 1 << num {
            self.error = true;
            return false;
        }
        if num == 0 {
            return true;
        }
        let mut i = (self.pos / 8) as usize;
        let mut b = self.pos - i as i64 * 8;
        self.pos += num;
        let mut byte = if i < self.data.len() { self.data[i] as u64 } else { 0 };
        let mut j = 0; // number of bits written
        loop {
            let mut nb = num;
            if nb + b > 8 {
                nb = 8 - b; // num bits to write in this byte
            }
            num -= nb; // num bits remaining to write
            let mask = (0xff << b) & (0xff >> (8 - b - nb)); // mask for bits to set
            // add bits to current byte
            byte |= shl(val as u64, b - j) & mask;
            if i < self.data.len() {
                self.data[i] = byte as u8;
            } else {
                self.data.push(byte as u8);
            }
            if num == 0 {
                break;
            }
            j += nb;
            i += 1;
            (byte, b) = (0, 0); // start a new byte
        }
        true
    }

    /// SkipBits
    fn skip(&mut self, num: i64) {
        self.pos += num;
    }

    /// GetSel4
    pub(super) fn get_sel4(&mut self, a: &[[i64; 2]; 4]) -> i64 {
        let [num, add] = a[self.get(2) as usize];
        self.get(num) + add
    }

    /// SetSel4
    pub(super) fn set_sel4(&mut self, a: &[[i64; 2]; 4], val: i64) -> bool {
        for (sel, &[num, add]) in a.iter().enumerate() {
            if val < add || val >= (1 << num) + add {
                continue;
            }
            self.set(2, sel as i64);
            self.set(num, val - add);
            return true;
        }
        self.error = true;
        false
    }

    /// CopyBits (into self)
    fn copy(&mut self, src: &mut Bits, pos: i64, end: i64) {
        let mut pos = pos;
        src.pos = pos;
        while pos < end {
            let mut nb = end - pos;
            if nb > 32 {
                nb = 32; // copy max 32 bits at once
            }
            let v = src.get(nb);
            self.set(nb, v);
            pos += nb;
        }
        if src.error {
            self.error = true; // propagate errors
        }
    }

    /// CopyBits of everything written to `src`
    fn copy_all(&mut self, src: &mut Bits) {
        let end = src.pos;
        self.copy(src, 0, end);
    }
}

/// `$tagName{$type}`
fn tag_name(it: &mut Interp, type_: &str) -> Value {
    crate::runtime::lex_hash(it, MODULE, "tagName").get(type_)
}

/// `$et->VPrint(LEVEL, MSG)`
fn vprint(it: &mut Interp, et: &Value, level: i64, msg: Value) -> ER<()> {
    m(it, et, "VPrint", vec![n(level), msg])?;
    Ok(())
}

/// `$et->VPrint(LEVEL, "$$et{INDENT}MSG")`
fn vprint_indent(it: &mut Interp, et: &Value, level: i64, msg: &str) -> ER<()> {
    let s = pl::concat(&et.get("INDENT"), &pl::s(msg));
    vprint(it, et, level, s)
}

fn warn(it: &mut Interp, et: &Value, msg: &str) -> ER<()> {
    m(it, et, "Warn", vec![pl::s(msg)])?;
    Ok(())
}

fn error(it: &mut Interp, et: &Value, msg: &str) -> ER<()> {
    m(it, et, "Error", vec![pl::s(msg)])?;
    Ok(())
}

/// `BrotliCompress($et, DATA, TYPE)`
fn brotli_compress(it: &mut Interp, et: &Value, data: Value, type_: &str) -> ER<Value> {
    pl::call(it, "Image::ExifTool::Jpeg2000::BrotliCompress", vec![et.clone(), data, pl::s(type_)])
}

/// The elements `KEYS` of a hash are restored after `f` (as those changed by
/// `local $$h{KEY}`), however it ends.
fn local_elems<T>(it: &mut Interp, h: &Value, keys: &[&str], f: impl FnOnce(&mut Interp) -> ER<T>) -> ER<T> {
    let saved: Vec<Option<Value>> = keys.iter().map(|k| h.exists(k).then(|| h.get(k))).collect();
    let r = f(it);
    for (k, v) in keys.iter().zip(saved) {
        match v {
            Some(v) => h.set(k, v),
            None => {
                h.delete(k);
            }
        }
    }
    r
}

/// The [NUM, OFFSET] selections that a caller of GetSel4/SetSel4 gave.
fn selection(a: &Value) -> ER<[i64; 2]> {
    let v = pl::aderef(a)?;
    Ok([arg(&v, 0).to_i64(), arg(&v, 1).to_i64()])
}

//------------------------------------------------------------------------------
/// Get bits from current position in data block (least-significant bit first)
/// Inputs: 0) Bits object (Pos,DataPt), 1) number of bits to read
/// Returns: value on success, or 0 on failure and sets Error in bits object
pub fn get_bits(_it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (bits, num) = (arg(&a, 0), arg(&a, 1));
    if !num.truthy() {
        return ret(n(0));
    }
    pl::at(107);
    let mut b = Bits::load(&bits)?;
    let val = b.get(num.to_i64());
    b.store(&bits, false)?;
    ret(n(val))
}

//------------------------------------------------------------------------------
/// Set bits at current position in data block (least-significant bit first)
/// Inputs: 0) Bits object (Pos,DataPt), 1) number of bits to set, 2) value
/// Returns: true on success and writes the bit stream to DataPt
pub fn set_bits(_it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (bits, num, val) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    pl::at(144);
    let mut b = Bits::load(&bits)?;
    let ok = b.set(num.to_i64(), val.to_i64());
    b.store(&bits, true)?;
    ret(n(ok as i64))
}

//------------------------------------------------------------------------------
/// Skip bits in data block
/// Inputs: 0) Bits object (Pos,DataPt), 1) number of bits to skip
/// Returns: new bit position
pub fn skip_bits(_it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (bits, num) = (arg(&a, 0), arg(&a, 1));
    let pos = pl::add(&bits.get("Pos"), &num);
    bits.set("Pos", pos.clone());
    ret(pos)
}

//------------------------------------------------------------------------------
/// Read bits with a 4-choice bit selector
/// Inputs: 0) Bits object (Pos,DataPt), 1-4) array refs for [n,offset] selections,
/// Returns: value or 0 on error and sets Error flag
pub fn get_sel4(_it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let bits = arg(&a, 0);
    pl::at(107);
    let mut b = Bits::load(&bits)?;
    let sel = arg(&a, b.get(2) as usize + 1);
    if !sel.truthy() {
        b.error = true;
        b.store(&bits, false)?;
        return ret(n(0));
    }
    pl::at(185);
    let [num, add] = selection(&sel)?;
    let val = b.get(num) + add;
    b.store(&bits, false)?;
    ret(n(val))
}

//------------------------------------------------------------------------------
/// Set bits with a 4-choice bit selector
/// Inputs: 0) Bits object (Pos,DataPt), 1-4) selections, 5) value
/// Returns: 1 on success and sets bits in bitstream, otherwise sets $$bits{Error}
pub fn set_sel4(_it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let bits = arg(&a, 0);
    pl::at(198);
    let sel = [selection(&arg(&a, 1))?, selection(&arg(&a, 2))?, selection(&arg(&a, 3))?, selection(&arg(&a, 4))?];
    pl::at(144);
    let mut b = Bits::load(&bits)?;
    let ok = b.set_sel4(&sel, arg(&a, 5).to_i64());
    b.store(&bits, true)?;
    ret(n(ok as i64))
}

//------------------------------------------------------------------------------
/// Copy bits from one bitstream to another
/// Inputs: 0) destination bitstream, 1) source bitstream,
///         2) source start bit (default 0), 3) source end bit (default current Pos)
/// Notes: If bit positions are omitted, copies all bits from source up to current Pos
pub fn copy_bits(_it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (dst, src, pos, end) = (arg(&a, 0), arg(&a, 1), arg(&a, 2), arg(&a, 3));
    pl::at(107);
    let (mut d, mut s) = (Bits::load(&dst)?, Bits::load(&src)?);
    let end = if end.is_undef() { s.pos } else { end.to_i64() };
    d.copy(&mut s, pos.to_i64(), end);
    s.store(&src, false)?;
    d.store(&dst, true)?;
    ret(src.get("Error")) // (the value of `$$dst{Error} = 1 if $$src{Error}`)
}

//------------------------------------------------------------------------------
/// Write 'Exif' and 'xml ' metadata boxes, or compressed 'brob' if specified
/// Inputs: 0) ExifTool ref, 1) output buffer ref, 2) box metadata hash ref
/// Returns: 1 on success
pub fn write_meta_boxes(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, outfile, box_meta) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    ret(n(write_meta_boxes1(it, &et, &outfile, &box_meta)? as i64))
}

fn write_meta_boxes1(it: &mut Interp, et: &Value, outfile: &Value, box_meta: &Value) -> ER<bool> {
    for type_ in ["Exif", "xml "] {
        let meta = box_meta.get(type_);
        if !meta.truthy() {
            continue;
        }
        let pt = meta.get("DataPt");
        if !pt.truthy() {
            continue;
        }
        let hdr = Value::bytes(if type_ == "Exif" { &b"\0\0\0\0"[..] } else { b"" });
        let mut compress = et.path(&["OPTIONS", "Compress"]);
        if compress.is_undef() {
            // default is to keep it compressed if it was in a brob box
            if meta.get("BoxID").truthy() && meta.get("BoxID").eq_str("brob") {
                compress = n(1);
            }
        }
        if compress.truthy() {
            pl::at(246);
            let data = pl::concat(&hdr, &pl::sderef(&pt)?);
            let dat = brotli_compress(it, et, data, type_)?;
            if !dat.is_undef() {
                let len = pl::pack("N", &[pl::add(&pl::length(&dat), &n(12))])?;
                if !write(it, outfile, &[len, pl::s("brob"), pl::s(type_), dat])? {
                    return Ok(false);
                }
                let msg = cat(&[&pl::s("  Writing Brotli-compressed "), &tag_name(it, type_), &pl::s("\n")]);
                vprint(it, et, 0, msg)?;
                continue;
            }
        }
        pl::at(253);
        let data = pl::sderef(&pt)?;
        let len = pl::pack("N", &[pl::add(&pl::add(&pl::length(&data), &pl::length(&hdr)), &n(8))])?;
        if !write(it, outfile, &[len, pl::s(type_), hdr, data])? {
            return Ok(false);
        }
        let msg = cat(&[&pl::s("  Writing "), &tag_name(it, type_), &pl::s("\n")]);
        vprint(it, et, 0, msg)?;
    }
    Ok(true)
}

/// The selections of the type of an APP segment.
const APP_TYPE: [[i64; 2]; 4] = [[0, 0], [0, 1], [1, 2], [2, 4]];
/// The selections of the length of the tail data.
const TAIL_LEN: [[i64; 2]; 4] = [[0, 0], [8, 1], [16, 257], [22, 65793]];

//------------------------------------------------------------------------------
/// Write new jbrd box and associated metadata boxes
/// Inputs: 0) ExifTool ref, 1) output buffer ref, 2) source JPEG ref
/// Returns: 1 on success
pub fn write_jbrd(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, outfile, data_pt) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    ret(n(write_jbrd1(it, &et, &outfile, &data_pt)? as i64))
}

fn write_jbrd1(it: &mut Interp, et: &Value, outfile: &Value, data_pt: &Value) -> ER<bool> {
    pl::at(266);
    let data = pl::sderef(data_pt)?.to_bytes();
    let data_len = data.len();
    let jbrd = et.get("jbrdInfo");
    if !jbrd.truthy() {
        return Ok(false);
    }
    let mut bits = Bits::default(); // new jbrd bitstream
    let mut app_bits = Bits::default();
    let mut com_bits = Bits::default();
    let (mut payload, mut comments): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    // scan through the JPG segments and build APP/COM segment
    let mut pos = 2; // (skip JPEG SOI)
    let mut box_meta = jbrd.get("BoxMeta");
    if !box_meta.truthy() {
        box_meta = Value::new_hash();
    }
    let xmp_app1hdr = it.get_scalar("Image::ExifTool::xmpAPP1hdr").to_bytes();
    let xmp_hdr = pl::re_dyn(&[b"^..", &xmp_app1hdr[..]].concat(), "s")?;
    //
    // Iterate through the segments of the edited JPEG, creating bit objects for each
    // section of the jbrd bitstream that may change, and generating a new payload
    //
    bits.set(1, jbrd.get("GreyFlag").to_i64());
    while pos + 1 < data_len {
        if data[pos] != 0xff {
            return Ok(false);
        }
        let marker = data[pos + 1] as i64;
        pos += 2;
        if marker == 0xd9 {
            break;
        }
        if marker == 0xda {
            pos += 15; // (ignore SOS)
            continue;
        }
        // (only markers 0xfe and 0xe0-0xef remain)
        bits.set(6, marker - 0xc0);
        let nn = data_len - pos;
        if nn < 2 {
            return Ok(false); // (internal error)
        }
        let tmp = Value::bytes(&data[pos..pos + nn.min(32)]); // get start of segment
        let nn = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        if pos + nn > data_len {
            return Ok(false);
        }
        // (from the marker's second byte, its 0xff not stored)
        let segment = &data[pos - 1..pos + nn];
        if marker == 0xfe {
            comments.extend_from_slice(segment);
            com_bits.set(16, nn as i64); // (length - 1)
        } else if re(r"^..Exif\0\0", "s").is_match(&tmp) && !(box_meta.get("Exif").truthy() && box_meta.get("Exif").get("DataPt").truthy()) {
            // (first one is main)
            let dat = pl::substr(&pl::sderef(data_pt)?, pos as i64 + 8, Some(nn as i64 - 8)); // main EXIF
            let len = pl::length(&dat).to_i64();
            box_meta.get_or_new_hash("Exif").set("DataPt", pl::sref(dat));
            app_bits.set_sel4(&APP_TYPE, 2);
            // (interesting: length is calculated as if it is stored as an
            // unknown APP segment, even though it isn't.  Same for XMP)
            // +9 for APP 0xe1, size word and "Exif\0\0" header (0xff not stored)
            // -1 because appLens are stored with as the value - 1
            app_bits.set(16, len + 9 - 1);
        } else if xmp_hdr.is_match(&tmp) {
            let hlen = xmp_app1hdr.len() as i64;
            let dat = pl::substr(&pl::sderef(data_pt)?, pos as i64 + 2 + hlen, Some(nn as i64 - 2 - hlen)); // main XMP
            let len = pl::length(&dat).to_i64();
            box_meta.get_or_new_hash("xml ").set("DataPt", pl::sref(dat));
            app_bits.set_sel4(&APP_TYPE, 3);
            app_bits.set(16, len + 3 + hlen - 1);
        } else {
            // extended EXIF/XMP and other unknown APP segments
            payload.extend_from_slice(segment);
            app_bits.set_sel4(&APP_TYPE, 0);
            app_bits.set(16, nn as i64); // (length - 1)
        }
        pos += nn;
        if pos + 2 > data_len {
            return Ok(false);
        }
    }
    // add back ICC segments (order doesn't matter -- easiest to just put them last)
    for seg in jbrd.get("Segment").items() {
        if !seg.at(0).eq_str("1") {
            continue;
        }
        bits.set(6, 0xee - 0xc0); // ICC segment
        app_bits.set_sel4(&APP_TYPE, 1);
        app_bits.set(16, seg.at(2).to_i64() - 1);
    }
    // add comments after APP segments in payload
    payload.extend_from_slice(&comments);
    // write remaining JPEG markers to list
    for marker in jbrd.get("Markers").items() {
        let marker = marker.to_i64();
        if marker == 0xd8 || marker == 0xfe || marker & 0xf0 == 0xe0 {
            continue;
        }
        bits.set(6, marker - 0xc0);
    }
    // add intermarker and trailer data to jbrd payload
    if !jbrd.get("Intermarkers").is_undef() {
        payload.extend_from_slice(&jbrd.get("Intermarkers").to_bytes());
    }
    let tail_len = data_len as i64 - pos as i64;
    if tail_len > 0 {
        payload.extend_from_slice(&data[pos..]);
    }
    // Brotli-compress the completed payload
    let payload = brotli_compress(it, et, Value::bytes(payload), "jbrd")?;
    if payload.is_undef() {
        return Ok(false);
    }
    //
    // Combine all edited fields of the bitstream with the sections of the old
    // bitstream that didn't change, then add the Brotli payload and write to file
    //
    pl::at(107);
    let mut src_bits = Bits::new(0, pl::sderef(&jbrd.get("DataPt"))?.to_bytes().to_vec()); // original jbrd bitstream
    let bit_pos: Vec<i64> = jbrd.get("BitPos").items().iter().map(|v| v.to_i64()).collect(); // list of key bit positions in source bitstream
    let bit_pos = |i: usize| bit_pos.get(i).copied().unwrap_or(0);
    bits.copy_all(&mut app_bits); // add AppMarker table
    bits.copy_all(&mut com_bits); // comment lengths
    // copy unchanged bits up to tail length
    bits.copy(&mut src_bits, bit_pos(0), bit_pos(1));
    bits.set_sel4(&TAIL_LEN, tail_len); // set tail length
    bits.copy(&mut src_bits, bit_pos(2), bit_pos(3)); // copy remaining bits
    if bits.error {
        return Ok(false);
    }
    let jbrd_dat = pl::concat(&Value::bytes(bits.data), &payload); // add Brotli-compressed payload stream
    let len = pl::pack("N", &[pl::add(&pl::length(&jbrd_dat), &n(8))])?;
    if !write(it, outfile, &[len, pl::s("jbrd"), jbrd_dat])? {
        return Ok(false);
    }
    vprint_indent(it, et, 0, "Rewriting JPEGReconstructionData\n")?;
    //
    // Finally, write the main EXIF and XMP, compressing if required
    //
    write_meta_boxes1(it, et, outfile, &box_meta)?;
    Ok(true)
}

//------------------------------------------------------------------------------
/// Finish processing jbrd-related metadata by rebuilding the JPEG then processing it
/// Inputs: 0) ExifTool ref, 1) dirInfo ref
/// Returns: 1 on success
///
/// We have already processed jbrd and EXIF/XMP, and generated an ExifTool
/// jbrdInfo member with the following elements:
///   DataPt - original jbrd box data
///   Markers - list of JPEG markers
///   BitPos - bit positions: 0) end of comLens, 1/2) start/end of tailLen, 3) bitstream end
///   Intermarkers - intermarker data from uncompressed jbrd payload
///   Trailer - tail data from uncompressed jbrd payload
///   Segment - list of APP/COM segments: [type,payOff,payLen,data]
///   BoxMeta - hash for 'xml ' and 'Exif' box DataPt and BoxID (may be compressed 'brob')
pub fn finish_jbrd(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, dir_info) = (arg(&a, 0), arg(&a, 1));
    let outfile = dir_info.get("OutFile");
    let mut err = false;
    let old_changed = et.get("CHANGED");
    let jbrd = et.get("jbrdInfo");
    if !jbrd.truthy() {
        return ret(n(0));
    }
    let is_writing = et.get("IsWriting").truthy();
    let verbose = if is_writing { n(0) } else { et.path(&["OPTIONS", "Verbose"]) };
    let mut box_list: Vec<(Value, Value)> = vec![(pl::s("jbrd"), jbrd.get("DataPt"))]; // list of boxes to write if nothing changes
    //
    // Construct a JPEG file with metadata from the 'Exif' and 'xml ' boxes
    // and the extended EXIF/XMP and COM segments from the 'jbrd' box Brotli data
    //
    let jbrd_exists_tag = crate::runtime::lex_scalar(it, MODULE, "jbrdExistsTag").borrow().clone();
    let del_jbrd = is_writing && m(it, &et, "GetNewValueHash", vec![jbrd_exists_tag])?.truthy();
    let mut jpg: Vec<u8> = b"\xff\xd8".to_vec();
    let mut box_meta = jbrd.get("BoxMeta");
    if !box_meta.truthy() {
        box_meta = Value::new_hash();
    }
    let del = et.get("DEL_GROUP");
    let del_all = del.get("*").truthy();
    let segments = || jbrd.get("Segment").items();
    for type_ in ["Exif", "xml "] {
        let is_exif = type_ == "Exif";
        let meta = box_meta.get(type_);
        if !meta.truthy() {
            continue;
        }
        let name = tag_name(it, type_);
        let del_type = del.get(name.to_bytes()).truthy();
        if del_all || del_type {
            vprint(it, &et, 0, cat(&[&pl::s("  Deleting "), &name, &pl::s("\n")]))?;
            box_meta.delete(type_);
            inc_changed(&et);
        } else {
            let mut data_pt = meta.get("DataPt");
            meta.delete("DataPt");
            box_list.push((meta.get("BoxID"), data_pt.clone()));
            if meta.get("BoxID").eq_str("brob") {
                pl::at(411);
                let data = pl::substr(&pl::sderef(&data_pt)?, 4, None);
                let dat = pl::call(it, "Image::ExifTool::Jpeg2000::BrotliUncompress", vec![et.clone(), data, pl::s(type_)])?;
                if !dat.truthy() {
                    break;
                }
                let len = pl::length(&dat);
                data_pt = pl::sref(dat);
                if pl::gt(&verbose, &n(2)) {
                    vprint(it, &et, 0, cat(&[&et.get("INDENT"), &pl::s(&format!(" Uncompressed Brotli '{type_}' box (")), &len, &pl::s(" bytes):\n")]))?;
                    m(it, &et, "VerboseDump", vec![data_pt.clone()])?;
                }
            }
            pl::at(420);
            let data = pl::sderef(&data_pt)?;
            let data_len = pl::length(&data).to_i64();
            if data_len > 65533 && !del_jbrd {
                let str_ = format!("Box '{type_}' too large for recoverable JPG");
                if outfile.truthy() {
                    error(it, &et, &str_)?;
                } else {
                    warn(it, &et, &str_)?;
                }
                break;
            }
            if is_exif {
                if data_len < 4 {
                    warn(it, &et, "Short Exif data")?;
                    continue;
                }
                let nn = pl::unpack1("N", &data)?.to_i64() + 4;
                if data_len < nn {
                    warn(it, &et, "Bad Exif header")?;
                    continue;
                }
                let len = data_len + 8 - nn;
                let tiff = pl::substr(&data, nn, None);
                if del_jbrd {
                    // deleting jbrd box, so assemble full EXIF
                    meta.set("DataPt", pl::sref(tiff));
                } else {
                    if len > 65535 {
                        warn(it, &et, "Exif too large")?;
                        break;
                    }
                    jpg.extend_from_slice(b"\xff\xe1");
                    jpg.extend_from_slice(&pl::pack("n", &[n(len)])?.to_bytes());
                    jpg.extend_from_slice(b"Exif\0\0");
                    jpg.extend_from_slice(&tiff.to_bytes());
                }
            } else if del_jbrd {
                meta.set("DataPt", data_pt.clone());
                m(it, &et, "SetNewValue", vec![pl::s("ForceWrite"), pl::s("XMP")])?; // (to reassemble into a single packet)
            } else {
                let hdr = it.get_scalar("Image::ExifTool::xmpAPP1hdr").to_bytes();
                let len = data_len + 2 + hdr.len() as i64;
                if len > 65535 {
                    warn(it, &et, "XMP too large")?;
                    break;
                }
                jpg.extend_from_slice(b"\xff\xe1");
                jpg.extend_from_slice(&pl::pack("n", &[n(len)])?.to_bytes());
                jpg.extend_from_slice(&hdr);
                jpg.extend_from_slice(&data.to_bytes());
            }
        }
        // add (or delete) corresponding extended segments
        let xmp_ext_hdr = it.get_scalar("Image::ExifTool::xmpExtAPP1hdr").to_bytes();
        let xmp_ext = pl::re_dyn(&[br"^\xff\xe1..", &xmp_ext_hdr[..]].concat(), "s")?;
        for seg in segments() {
            if !(seg.at(0).eq_str("0") && !del_all) {
                continue;
            }
            let data = seg.at(3);
            pl::at(451);
            pl::warn_uninit(it, &data, "", "pattern match (m//)")?;
            if !(if is_exif { re(r"^\xff\xe1..Exif\0\0", "s").is_match(&data) } else { xmp_ext.is_match(&data) }) {
                continue;
            }
            if del_type {
                vprint(it, &et, 0, cat(&[&pl::s("  Deleting extended "), &name, &pl::s("\n")]))?;
                inc_changed(&et);
            } else if del_jbrd {
                // deleting jbrd box, so assemble EXIF/XMP for separate processing
                // (blindly assemble extended XMP boxes. will work  most of the time)
                let pt = meta.get("DataPt");
                pl::at(459);
                let more = pl::substr(&data, if is_exif { 10 } else { 79 }, None);
                let all = pl::concat(&pt.deref(), &more);
                if pt.is_undef() {
                    meta.set("DataPt", pl::sref(all));
                } else {
                    pl::set_deref(&pt, all)?;
                }
            } else {
                jpg.extend_from_slice(&data.to_bytes());
            }
            seg.set_at(0, n(-1)); // (don't write later)
        }
    }
    //
    // We didn't reconstruct the JPEG if we are deleting the 'jbrd' box.
    // Instead we accumulated the EXIF/XMP together with their extended segments.
    // Process these and write them as standalone 'Exif' and 'xml ' boxes.
    //
    if del_jbrd {
        vprint(it, &et, 0, pl::s("  Deleting JPEGReconstructionData"))?;
        // we are deleting the 'jbrd' box -- process EXIF/XMP and write without segmenting
        for type_ in ["Exif", "xml "] {
            let meta = box_meta.get(type_);
            if !meta.truthy() || !meta.get("DataPt").truthy() {
                continue;
            }
            let di = Value::new_hash();
            di.set("DirName", tag_name(it, type_));
            di.set("DataPt", meta.get("DataPt"));
            let (tbl, proc_);
            if type_ == "Exif" {
                tbl = call(it, "GetTagTable", vec![pl::s("Image::ExifTool::Exif::Main")])?;
                proc_ = Value::Code(it.sub_ref("Image::ExifTool::WriteTIFF"));
            } else {
                tbl = call(it, "GetTagTable", vec![pl::s("Image::ExifTool::XMP::Main")])?;
                proc_ = Value::Undef;
            }
            let dat = m(it, &et, "WriteDirectory", vec![di, tbl, proc_])?;
            let pt = if !dat.is_undef() { pl::sref(dat) } else { meta.get("DataPt") };
            pl::at(487);
            if !pl::length(&pl::sderef(&pt)?).truthy() {
                box_meta.delete(type_);
                continue;
            }
            meta.set("DataPt", pt);
        }
        write_meta_boxes1(it, &et, &outfile, &box_meta)?;
        inc_changed(&et);
        et.set("jbrdInfo", n(0));
        return ret(n(1));
    }
    //
    // Continue rebuilding JPEG
    //
    // add/delete comment segments
    let (mut deleted_com, mut deleted_app) = (false, false);
    for seg in segments() {
        if !seg.at(0).eq_str("COM") {
            continue;
        }
        if del.get("File").truthy() || del_all {
            deleted_com = true;
            continue;
        }
        pl::at(503);
        pl::warn_uninit(it, &seg.at(3), "", "concatenation (.) or string")?;
        jpg.extend_from_slice(&seg.at(3).to_bytes());
    }
    // add/delete remaining APP segments
    for seg in segments() {
        if !seg.at(0).eq_str("0") {
            continue;
        }
        if del_all {
            deleted_app = true;
            continue;
        }
        pl::at(509);
        pl::warn_uninit(it, &seg.at(3), "", "concatenation (.) or string")?;
        jpg.extend_from_slice(&seg.at(3).to_bytes());
    }
    if deleted_com || deleted_app {
        let str_ = match (deleted_com, deleted_app) {
            (true, true) => "COM and APP",
            (true, false) => "COM",
            _ => "APP",
        };
        vprint(it, &et, 0, pl::s(&format!("  Deleting {str_} segments\n")))?;
        inc_changed(&et);
    }
    // finish the JPG file (dummy SOS is necessary to trigger scan for trailers)
    jpg.extend_from_slice(b"\xff\xda\x00\x0c\x03\x01\x00\x02\x11\x03\x11\x00\x3f\x00\xb3\x00\x1f\xff\xd9");
    if !jbrd.get("Trailer").is_undef() {
        // add trailer
        if del.get("Trailer").truthy() || del_all {
            vprint(it, &et, 0, pl::s("  Deleting Trailer\n"))?;
            inc_changed(&et);
        } else {
            jpg.extend_from_slice(&jbrd.get("Trailer").to_bytes());
        }
        jbrd.delete("Trailer");
    }
    let jpg_len = jpg.len();
    let jpg = pl::sref(Value::bytes(jpg));
    let di = Value::new_hash();
    di.set("DataPt", jpg.clone());
    di.set("DirName", pl::s("jbrd"));
    local_elems(it, &et, &["FILE_TYPE", "PROCESSED", "INDENT"], |it| {
        et.set("FILE_TYPE", pl::s("JPEG"));
        et.set("PROCESSED", Value::new_hash());
        et.set("INDENT", pl::s("  "));

        if outfile.truthy() {
            let raf = m(it, &pl::s("File::RandomAccess"), "new", vec![jpg])?;
            di.set("RAF", raf);
            let out_jpeg = cell(pl::s(""));
            di.set("OutFile", Value::ScalarRef(out_jpeg.clone()));
            // temporarily set Compact NoPadding flag if this will be Brotli-compressed
            let compact = et.get_or_new_hash("OPTIONS").get_or_new_hash("Compact");
            local_elems(it, &compact, &["NoPadding"], |it| {
                compact.set("NoPadding", compact.get("NoPadding"));
                let xml = box_meta.get("xml ");
                if et.path(&["OPTIONS", "Compress"]).truthy() || (xml.truthy() && xml.get("BoxID").eq_str("brob")) {
                    compact.set("NoPadding", n(1));
                }
                local_elems(it, &et, &["PATH"], |it| {
                    et.set("PATH", Value::new_array(vec![pl::s("JPEG")]));
                    vprint(it, &et, 0, pl::s("---- Reconstructed JPEG ----\n"))?;
                    let r = m(it, &et, "WriteJPEG", vec![di.clone()])?;
                    if !pl::num_eq(&r, &n(1)) {
                        err = true;
                    }
                    vprint(it, &et, 0, pl::s("----------------------------\n"))?;
                    if pl::num_eq(&old_changed, &et.get("CHANGED")) {
                        // nothing changed, so copy original jbrd/Exif/xml boxes
                        for (id, pt) in &box_list {
                            pl::at(548);
                            let data = pl::sderef(pt)?;
                            let len = pl::pack("N", &[pl::length(&data)])?;
                            if !write(it, &outfile, &[id.clone(), len, data])? {
                                err = true;
                            }
                        }
                    } else {
                        box_list.clear(); // free some memory
                        // generate new jbrd from this JPEG and write jbrd/Exif/xml boxes
                        if !write_jbrd1(it, &et, &outfile, &Value::ScalarRef(out_jpeg.clone()))? {
                            error(it, &et, "Error writing jbrd box")?;
                        }
                    }
                    if err {
                        error(it, &et, "Write error")?;
                    }
                    Ok(())
                })
            })?;
        } else if jpg_len > 21 {
            // does JPEG contain any metadata?
            et.set("jbrdInfo", n(0)); // (in case JPEG contains embedded Jpeg2000 information)
            local_elems(it, &et, &["PATH"], |it| {
                et.set("PATH", Value::new_array(vec![pl::s("JPEG")]));
                vprint(it, &et, 0, pl::s("---- Reconstructed JPEG ----\n"))?;
                m(it, &et, "ProcessJPEG", vec![di.clone()])?;
                vprint(it, &et, 0, pl::s("----------------------------\n"))
            })?;
        } else {
            vprint(it, &et, 0, pl::s("  | |  (no metadata for reconstructed JPEG)\n"))?;
        }
        Ok(())
    })?;
    et.set("jbrdInfo", n(0)); // process the rest of the file normally
    ret(n(1))
}

//------------------------------------------------------------------------------
/// Read JPEG reconstruction data ('jbrd' box)
/// Inputs: 0) ExifTool ref, 1) dirInfo ref, 2) tag table ref (not used)
/// Returns: 1 on success
pub fn process_jbrd(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, dir_info, tag_tbl) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    if !et.truthy() {
        return ret(n(1)); // (dummy access to load the module)
    }
    let is_writing = et.get("IsWriting").truthy();
    let jbrd = et.get("jbrdInfo");
    if !jbrd.truthy() {
        return ret(n(0));
    }
    let data_pt = dir_info.get("DataPt");
    pl::at(107);
    let mut bits = Bits::new(0, pl::sderef(&data_pt)?.to_bytes().to_vec());
    let mut num_markers: HashMap<i64, i64> = HashMap::from([(0xe0, 0), (0xfe, 0), (0xda, 0), (0xff, 0)]);
    let mut markers: Vec<i64> = Vec::new();
    let mut jpg_seg: Vec<Value> = Vec::new();
    let mut jbrd_bit_pos: Vec<Value> = Vec::new();
    //
    // Read the jbrd bitstream
    //
    let verbose = if is_writing {
        n(0)
    } else {
        let v = et.path(&["OPTIONS", "Verbose"]);
        m(it, &et, "VerboseDir", vec![pl::s("JPEGReconstructionData")])?;
        m(it, &et, "HandleTag", vec![tag_tbl, pl::s("JPEGReconstructionData"), pl::s("Exists")])?;
        v
    };
    let verbose1 = pl::gt(&verbose, &n(1));
    jbrd.set("GreyFlag", n(bits.get(1)));
    loop {
        let mut marker = 0xc0 + bits.get(6);
        markers.push(marker);
        // (`|| bits.error` is not in ExifTool 13.71: past the end of a damaged
        // box GetBits returns 0 forever, and perl loops until it has no memory
        // left. The error is reported below, as for the other reads.)
        if marker == 0xd9 || bits.error {
            break;
        }
        if marker & 0xf0 == 0xe0 {
            marker = 0xe0;
        }
        *num_markers.entry(marker).or_insert(0) += 1;
    }
    let num = |marker: i64| num_markers.get(&marker).copied().unwrap_or(0);
    if verbose.truthy() {
        let jpeg_marker = pl::pkg_hash(it, "Image::ExifTool::jpegMarker");
        let names: Vec<String> = markers
            .iter()
            .map(|&mk| {
                let name = jpeg_marker.get(mk.to_string());
                if name.truthy() {
                    name.to_text()
                } else if mk == 0xff {
                    "0xff".to_string()
                } else if mk > 0xe0 && mk <= 0xe0 + 15 {
                    format!("APP{}", mk - 0xe0)
                } else {
                    "UNK".to_string()
                }
            })
            .collect();
        vprint_indent(it, &et, 0, &format!("JPEG Markers: {}\n", names.join(" ")))?;
    }
    let mut pay_len = 0;
    for _ in 0..num(0xe0) {
        // type: 0=unknown, 1=ICC, 2=EXIF, 3=XMP
        let type_ = bits.get_sel4(&APP_TYPE);
        let len = bits.get(16) + 1; // stored data length (0xff not stored)
        // unknown app segments are stored in jbrd payload
        jpg_seg.push(Value::new_array(vec![n(type_), n(pay_len), n(len)]));
        if verbose.truthy() {
            let str_ = match type_ {
                0 => "APP".to_string(),
                1 => "ICC".to_string(),
                2 => "EXIF".to_string(),
                3 => "XMP".to_string(),
                t => t.to_string(),
            };
            let pstr = if type_ == 0 { format!(" pos={pay_len}") } else { String::new() };
            vprint_indent(it, &et, 1, &format!("{str_} segment:{pstr} len={len}\n"))?;
        }
        if type_ == 0 {
            pay_len += len;
        }
    }
    for _ in 0..num(0xfe) {
        let len = bits.get(16) + 1; // comment length(s)
        jpg_seg.push(Value::new_array(vec![pl::s("COM"), n(pay_len), n(len)]));
        if verbose.truthy() {
            vprint_indent(it, &et, 1, &format!("COM segment: pos=0x{pay_len:x} len={len}\n"))?;
        }
        pay_len += len;
    }
    jbrd_bit_pos.push(n(bits.pos)); // 0) bit position at end of COM lengths
    let num_quant = bits.get(2) + 1;
    bits.skip(4 * num_quant); // skip quantTables
    let comp_type = bits.get(2);
    let num_comp;
    if comp_type == 3 {
        num_comp = bits.get(2) + 1;
        for _ in 1..=num_comp {
            bits.skip(8); // component ID's
        }
    } else if comp_type == 0 {
        num_comp = 1;
    } else {
        num_comp = 3;
    }
    bits.skip(2 * num_comp); // skip component Q indices
    let num_huff = bits.get_sel4(&[[0, 4], [3, 2], [4, 10], [6, 26]]);
    for _ in 0..num_huff {
        bits.skip(4); // ac,id,last
        let mut sum = 0;
        for _ in 1..=17 {
            sum += bits.get_sel4(&[[0, 0], [0, 1], [3, 2], [8, 0]]); // 17, not 16!!
        }
        for _ in 1..=sum {
            bits.get_sel4(&[[2, 0], [2, 4], [4, 8], [8, 1]]);
        }
    }
    for _ in 0..num(0xda) {
        let num_comps = bits.get(2) + 1;
        bits.skip(20 + 6 * num_comps);
        bits.get_sel4(&[[0, 0], [0, 1], [0, 2], [3, 3]]);
    }
    if num(0xdd) != 0 {
        bits.skip(16);
    }
    for _ in 0..num(0xda) {
        let num_reset = bits.get_sel4(&[[0, 0], [2, 1], [4, 4], [16, 20]]);
        for _ in 1..=num_reset {
            bits.get_sel4(&[[0, 0], [3, 1], [5, 9], [28, 41]]);
        }
        let extra_runs = bits.get_sel4(&[[0, 0], [2, 1], [4, 4], [16, 20]]);
        for _ in 1..=extra_runs {
            bits.get_sel4(&[[0, 1], [2, 2], [4, 5], [8, 20]]);
            bits.get_sel4(&[[0, 0], [3, 1], [5, 9], [28, 41]]);
        }
    }
    let mut inter_len = 0;
    for _ in 0..num(0xff) {
        inter_len += bits.get(16);
    }
    pay_len += inter_len;
    jbrd_bit_pos.push(n(bits.pos)); // 1) bit position at start of tailLen
    let tail_len = bits.get_sel4(&TAIL_LEN);
    jbrd_bit_pos.push(n(bits.pos)); // 2) bit position at end of tailLen
    pay_len += tail_len;
    if bits.get(1) != 0 {
        let nb = bits.get(24);
        bits.skip(nb); // skip any padding
    }
    jbrd_bit_pos.push(n(bits.pos)); // 3) bit position at end of bitstream
    let pos = (bits.pos + 7) / 8;
    if verbose1 {
        vprint_indent(it, &et, 1, &format!("Num quantization tables: {num_quant}\n"))?;
        vprint_indent(it, &et, 1, &format!("Num Huffman tables: {num_huff}\n"))?;
        vprint_indent(it, &et, 1, &format!("Intermarker data length: {inter_len}\n"))?;
        vprint_indent(it, &et, 1, &format!("Tail data length: {tail_len}\n"))?;
        vprint_indent(it, &et, 1, &format!("Bitstream size: {} bits ({pos} bytes)\n", bits.pos))?;
    }
    //
    // Extract data from the Brotli-compressed stream:
    //   1) Unknown app markers
    //   2) COM segments
    //   3) intermarkers
    //   4) tail data
    //
    let more = bits.data.len() as i64 - pos;
    if bits.error || more < 1 || (more == 1 && pay_len != 0) {
        let str_ = "Error parsing jbrd bitstream";
        if is_writing {
            error(it, &et, str_)?;
        } else {
            warn(it, &et, str_)?;
        }
    }
    if verbose1 {
        vprint_indent(it, &et, 1, &format!("Compressed jbrd payload ({more} bytes):\n"))?;
        m(it, &et, "VerboseDump", vec![data_pt.clone(), pl::s("Start"), n(pos), pl::s("Base"), dir_info.get("Base")])?;
    }
    jbrd.set("Segment", Value::new_array(jpg_seg.clone()));
    if is_writing {
        // save necessary information for rewriting this box
        jbrd.set("DataPt", data_pt.clone());
        jbrd.set("Markers", Value::new_array(markers.iter().map(|&mk| n(mk)).collect()));
        jbrd.set("BitPos", Value::new_array(jbrd_bit_pos));
    }
    // all done here unless we need to uncompress any of the payload
    if !(pay_len > inter_len || is_writing && inter_len != 0) {
        return ret(n(1));
    }
    // special case: no need to uncompress if no intermarkers and deleting all metadata
    if is_writing && et.path(&["DEL_GROUP", "*"]).truthy() && inter_len == 0 {
        return ret(n(1));
    }

    pl::at(708);
    let data = pl::substr(&pl::sderef(&data_pt)?, pos, None);
    if data.is_undef() && crate::interp::eval::warnings_enabled(it) {
        // (perl takes the substr of an argument when the sub reads it, and
        // warns there: BrotliUncompress's `my (...) = @_`)
        let at = crate::interp::eval::location_suffix().replace("JXL.pm line 707", "Jpeg2000.pm line 902");
        it.warn(pl::s(&format!("substr outside of string{at}")))?;
    }
    let dat = pl::call(it, "Image::ExifTool::Jpeg2000::BrotliUncompress", vec![et.clone(), data, pl::s("jbrd"), n(pay_len)])?;
    if dat.is_undef() {
        et.set("jbrdInfo", n(0));
        return ret(n(0));
    }
    let len = pl::length(&dat).to_i64();
    if verbose1 {
        vprint_indent(it, &et, 1, &format!("Uncompressed jbrd payload ({len} bytes):\n"))?;
        m(it, &et, "VerboseDump", vec![pl::sref(dat.clone())])?;
    }
    if len != pay_len {
        let str_ = format!("Incorrect jbrd payload size (found {len} bytes, expected {pay_len})");
        if is_writing {
            error(it, &et, &str_)?;
        } else {
            warn(it, &et, &str_)?;
        }
        return ret(n(0));
    }
    // extract necessary information from Brotli stream for later processing
    // (wait until after we have the main EXIF/XMP)
    for seg in &jpg_seg {
        if !(seg.at(0).eq_str("0") || seg.at(0).eq_str("COM")) {
            continue;
        }
        // (contrary to documentation, COM segment data begins with 0xfe)
        let data = pl::concat(&Value::bytes(b"\xff"), &pl::substr(&dat, seg.at(1).to_i64(), Some(seg.at(2).to_i64())));
        seg.set_at(3, data.clone());
        if verbose1 {
            let str_ = if seg.at(0).truthy() { "COM" } else { "APP" };
            vprint_indent(it, &et, 1, &format!("{str_} data: pos=0x{:x} len={}\n", seg.at(1).to_i64(), seg.at(2).to_i64()))?;
            m(it, &et, "VerboseDump", vec![pl::sref(data), pl::s("Start"), n(1), pl::s("Addr"), seg.at(1)])?;
        }
    }
    if inter_len != 0 && (is_writing || verbose1) {
        let pos = pay_len - tail_len - inter_len;
        let data = pl::substr(&dat, pos, Some(inter_len));
        jbrd.set("Intermarkers", data.clone());
        if verbose1 {
            vprint_indent(it, &et, 1, &format!("Intermarker data: pos=0x{pos:x} len={inter_len}\n"))?;
            m(it, &et, "VerboseDump", vec![pl::sref(data), pl::s("Addr"), n(pos)])?;
        }
    }
    if tail_len != 0 {
        let pos = pay_len - tail_len;
        let data = pl::substr(&dat, pos, Some(tail_len));
        jbrd.set("Trailer", data.clone());
        if verbose1 {
            vprint_indent(it, &et, 1, &format!("Tail data: pos=0x{pos:x} len={tail_len}\n"))?;
            m(it, &et, "VerboseDump", vec![pl::sref(data), pl::s("Addr"), n(pos)])?;
        }
    }
    ret(n(1))
}

//------------------------------------------------------------------------------
/// Extract parameters from JPEG XL codestream
/// Inputs: 0) ExifTool ref, 1) dirInfo ref (with DataPt), 2) optional tag table ref
/// Returns: 1 on success
pub fn process_jxl_codestream(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, dir_info, mut tag_tbl) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    let data_pt = dir_info.get("DataPt");

    pl::at(760);
    let data = pl::sderef(&data_pt)?;
    if !re(r"^(\0\0\0\0)?\xff\x0a", "").is_match(&data) {
        // validate codestream
        return ret(n(if tag_tbl.truthy() { 1 } else { 0 })); // fail if it was a JXL codestream file
    }
    // ignore if already extracted (ie. subsequent jxlp boxes)
    if et.get("ProcessedJXLCodestream").truthy() {
        return ret(n(1));
    }
    et.set("ProcessedJXLCodestream", n(1));
    m(it, &et, "VerboseDir", vec![pl::s("JXLCodestream")])?;
    // work with first 64 bytes of codestream data
    // (and add padding if necessary to avoid unpacking past end of data)
    let mut dat = if pl::gt(&pl::length(&data), &n(64)) {
        pl::substr(&data, 0, Some(64))
    } else if pl::lt(&pl::length(&data), &n(18)) {
        pl::concat(&data, &Value::bytes([0u8; 18])) // (so we'll have a minimum 14 bytes to work with)
    } else {
        data.clone()
    };
    re(r"^\0\0\0\0", "s").subst(&mut dat, false, |_| Vec::new()); // remove jxlp header word
    let mut bits = Bits::new(16, dat.to_bytes().to_vec()); // (start at bit 16)
    const SIZE: [[i64; 2]; 4] = [[9, 1], [13, 1], [18, 1], [30, 1]];
    let (x, y);
    let small = bits.get(1);
    if small != 0 {
        y = n((bits.get(5) + 1) * 8);
    } else {
        y = n(bits.get_sel4(&SIZE));
    }
    let ratio = bits.get(3);
    if ratio > 0 {
        let r = [[1, 1], [12, 10], [4, 3], [3, 2], [16, 9], [5, 4], [2, 1]][(ratio - 1) as usize];
        x = pl::int(&pl::div(&pl::mul(&y, &n(r[0])), &n(r[1]))?);
    } else if small != 0 {
        x = n((bits.get(5) + 1) * 8);
    } else {
        x = n(bits.get_sel4(&SIZE));
    }
    if !tag_tbl.truthy() {
        tag_tbl = call(it, "GetTagTable", vec![pl::s("Image::ExifTool::JXL::Main")])?;
    }
    m(it, &et, "HandleTag", vec![tag_tbl.clone(), pl::s("ImageWidth"), x])?;
    m(it, &et, "HandleTag", vec![tag_tbl.clone(), pl::s("ImageHeight"), y])?;
    let mut orientation = 1;
    if bits.get(1) == 0 && bits.get(1) != 0 {
        orientation = bits.get(3) + 1;
    }
    m(it, &et, "HandleTag", vec![tag_tbl, pl::s("Orientation"), n(orientation)])?;
    ret(n(1))
}

//------------------------------------------------------------------------------
/// Read/write meta information in a JPEG XL image
/// Inputs: 0) ExifTool object reference, 1) dirInfo reference
/// Returns: 1 on success, 0 if this wasn't a valid JPEG XL file, -1 on write error
pub fn process_jxl(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, dir_info) = (arg(&a, 0), arg(&a, 1));
    let raf = dir_info.get("RAF");
    let outfile = dir_info.get("OutFile");
    let (mut hdr, mut buff) = (Value::Undef, Value::Undef);

    pl::at(818);
    if !read_eq(it, &raf, &mut hdr, &n(12))? {
        return ret(n(0));
    }
    if &hdr.to_bytes()[..] == b"\0\0\0\x0cJXL \x0d\x0a\x87\x0a" {
        // JPEG XL in ISO BMFF container
        et.set("IsJXL", n(1));
    } else if re(r"^\xff\x0a", "").is_match(&hdr) {
        // JPEG XL codestream
        if outfile.truthy() {
            if et.path(&["OPTIONS", "IgnoreMinorErrors"]).truthy() {
                m(it, &et, "Warn", vec![pl::s("Wrapped JXL codestream in ISO BMFF container")])?;
            } else {
                m(it, &et, "Error", vec![pl::s("Will wrap JXL codestream in ISO BMFF container for writing"), n(1)])?;
                return ret(n(0));
            }
            et.set("IsJXL", n(2));
            let buff = pl::sref(Value::bytes(b"\0\0\0\x0cJXL \x0d\x0a\x87\x0a\0\0\0\x14ftypjxl \0\0\0\0jxl "));
            // add metadata to empty ISO BMFF container
            let r = m(it, &pl::s("File::RandomAccess"), "new", vec![buff])?;
            dir_info.set("RAF", r);
        } else {
            m(it, &et, "SetFileType", vec![pl::s("JXL Codestream"), pl::s("image/jxl"), pl::s("jxl")])?;
            if et.get("ImageDataHash").truthy() && seek(it, &raf, n(0), 0)? {
                m(it, &et, "ImageDataHash", vec![raf.clone(), Value::Undef, pl::s("JXL")])?;
            }
            let di = Value::new_hash();
            di.set("DataPt", pl::sref(hdr.clone()));
            return process_jxl_codestream(it, vec![et.clone(), di], Want::Scalar);
        }
    } else {
        return ret(n(0));
    }
    if !seek(it, &raf, n(0), 0)? {
        error(it, &et, "Seek error")?;
        return ret(n(0));
    }

    // quickly scan ahead to first jxlc or main jxlp to see if jbrd box exists
    loop {
        if !read_eq(it, &raf, &mut buff, &n(8))? {
            break;
        }
        let mut box_len = pl::unpack1("N", &buff)?.to_i64() - 8; // length of box payload
        let box_id = pl::substr(&buff, 4, Some(4));
        if box_id.eq_str("jxlc") {
            break;
        }
        if box_len == -7 {
            if !read_eq(it, &raf, &mut buff, &n(8))? {
                break;
            }
            let hl = pl::unpack("N2", &buff)?;
            let (hi, lo) = (arg(&hl, 0), arg(&hl, 1));
            if hi.truthy() {
                warn(it, &et, "Can't currently handle JPEG 2000 boxes > 4 GB")?;
                break;
            }
            box_len = lo.to_i64() - 16; // length of remaining box data
        }
        if box_len < 0 {
            break;
        }
        if box_id.eq_str("jbrd") {
            et.set("jbrdInfo", Value::new_hash());
        } else if box_id.eq_str("jxlp") {
            if !(box_len > 1 && read(it, &raf, &mut buff, n(1))?.truthy()) {
                break;
            }
            if buff.to_bytes().first().is_some_and(|c| c & 0x80 != 0) {
                break;
            }
            if !seek(it, &raf, n(box_len - 1), 1)? {
                break;
            }
            continue;
        }
        if !seek(it, &raf, n(box_len), 1)? {
            break; // skip box data
        }
    }
    if !seek(it, &raf, n(0), 0)? {
        error(it, &et, "Seek error")?;
        return ret(n(0));
    }

    let success = pl::call(it, "Image::ExifTool::Jpeg2000::ProcessJP2", vec![et.clone(), dir_info.clone()])?;

    if outfile.truthy() && pl::gt(&success, &n(0)) && pl::num_eq(&et.get("IsJXL"), &n(2)) {
        // attach the JXL codestream box to the ISO BMFF file
        if !seek(it, &raf, n(0), 2)? {
            return ret(n(-1));
        }
        let size = m(it, &raf, "Tell", vec![])?;
        if !seek(it, &raf, n(0), 0)? {
            return ret(n(-1));
        }
        call(it, "SetByteOrder", vec![pl::s("MM")])?;
        let s32 = call(it, "Set32u", vec![pl::add(&size, &n(8))])?;
        if !write(it, &outfile, &[s32, pl::s("jxlc")])? {
            return ret(n(-1));
        }
        while read(it, &raf, &mut buff, n(65536))?.truthy() {
            if !write(it, &outfile, &[buff.clone()])? {
                return ret(n(-1));
            }
        }
    }
    ret(success)
}

/// Register the subs ported so far; the others still run from the Perl.
pub fn register(it: &mut Interp) {
    it.define_native("Image::ExifTool::JXL::GetBits", get_bits);
    it.define_native("Image::ExifTool::JXL::SetBits", set_bits);
    it.define_native("Image::ExifTool::JXL::SkipBits", skip_bits);
    it.define_native("Image::ExifTool::JXL::GetSel4", get_sel4);
    it.define_native("Image::ExifTool::JXL::SetSel4", set_sel4);
    it.define_native("Image::ExifTool::JXL::CopyBits", copy_bits);
    it.define_native("Image::ExifTool::JXL::WriteMetaBoxes", write_meta_boxes);
    it.define_native("Image::ExifTool::JXL::Write_jbrd", write_jbrd);
    it.define_native("Image::ExifTool::JXL::Finish_jbrd", finish_jbrd);
    it.define_native("Image::ExifTool::JXL::Process_jbrd", process_jbrd);
    it.define_native("Image::ExifTool::JXL::ProcessJXLCodestream", process_jxl_codestream);
    it.define_native("Image::ExifTool::JXL::ProcessJXL", process_jxl);
}
