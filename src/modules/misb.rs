//! Image::ExifTool::MISB (Image/ExifTool/MISB.pm), ported sub by sub (see docs/port/PORTING.md).
//!
//! Read Motion Industry Standards Board metadata

use crate::interp::eval::ER;
use crate::interp::{Interp, Want};
use crate::perl::{ops, Value};
use crate::pl::{self, arg, n, re, ret};

const MODULE: &str = "Image::ExifTool::MISB";

/// `Image::ExifTool::NAME(ARGS)` (the functions imported with :DataAccess :Utils).
fn call(it: &mut Interp, name: &str, args: Vec<Value>) -> ER<Value> {
    pl::call(it, &format!("Image::ExifTool::{name}"), args)
}

fn m(it: &mut Interp, et: &Value, name: &str, args: Vec<Value>) -> ER<Value> {
    pl::method(it, et, name, args)
}

/// Convert 16-bit half-precision float to a Perl number
/// Inputs: 0) data ref, 1) position in data
/// Returns: floating-point value
pub fn get_float16(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (data_pt, pos) = (arg(&a, 0), arg(&a, 1));
    ret(get_float16_v(it, &data_pt, &pos)?)
}

fn get_float16_v(it: &mut Interp, data_pt: &Value, pos: &Value) -> ER<Value> {
    let ival = call(it, "Get16u", vec![data_pt.clone(), pos.clone()])?.to_i64();
    let sign = (ival & 0x8000) << 16;
    let mut exp = (ival & 0x7c00) >> 10;
    let mut mant = ival & 0x03ff;
    let float;

    if exp == 0 {
        if mant == 0 {
            float = sign; // signed zero
        } else {
            // normalize subnormal number
            exp = 127 - 14;
            while mant & 0x0400 == 0 {
                mant <<= 1;
                exp -= 1;
            }
            mant &= 0x03ff;
            float = sign | (exp << 23) | (mant << 13);
        }
    } else if exp == 0x1f {
        // Inf or NaN (bias 255 in float)
        float = sign | 0x7f800000 | (mant << 13);
    } else {
        // normalized: adjust bias from 15 to 127 (+112)
        float = sign | ((exp + 112) << 23) | (mant << 13);
    }
    // unpack('f', pack('L', $float))
    pl::unpack1("f", &Value::bytes((float as u32).to_ne_bytes()))
}

/// Read a BER-OID value (untested)
/// Inputs: 0) data ref, 1) offset into data, 2) end offset, 3) update flag
/// Returns: integer value or undef on error
/// - updates input offset upon return if update flag is set
pub fn read_beroid(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (data_pt, mut pos, end, update) = (arg(&a, 0), arg(&a, 1), arg(&a, 2), arg(&a, 3));
    let val = read_beroid_v(it, &data_pt, &mut pos, &end)?;
    if val.is_undef() {
        return pl::ret_undef();
    }
    if update.truthy() {
        it.set_arg(1, pos)?;
    }
    ret(val)
}

/// ReadBEROID with the update flag set: `pos` is the caller's `$_[1]`.
/// (On error the offset is not updated, as in Perl.)
fn read_beroid_v(it: &mut Interp, data_pt: &Value, pos: &mut Value, end: &Value) -> ER<Value> {
    let mut p = pos.clone();
    let mut val = call(it, "Get8u", vec![data_pt.clone(), p.clone()])?.to_i64();
    p = pl::add(&p, &n(1));
    // handle multi-byte values
    if val & 0x80 != 0 {
        val &= 0x7f;
        loop {
            if val & 0xfe000000 != 0 || pl::ge(&p, end) {
                return Ok(Value::Undef);
            }
            let more = call(it, "Get8u", vec![data_pt.clone(), p.clone()])?.to_i64();
            p = pl::add(&p, &n(1));
            val = (val << 7) | (more & 0x7f);
            if more & 0x80 == 0 {
                break;
            }
        }
    }
    *pos = p;
    Ok(n(val))
}

/// Read an MISB IMAPB value
/// Inputs: 0) data ref, 1) position in data, 2) value length, 3/4) min/max scaling
/// Returns: decoded value or '<err>' on error
pub fn read_imapb(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    ret(read_imapb_v(it, &arg(&a, 0), &arg(&a, 1), &arg(&a, 2), &arg(&a, 3), &arg(&a, 4))?)
}

fn read_imapb_v(it: &mut Interp, data_pt: &Value, pos: &Value, len: &Value, min: &Value, max: &Value) -> ER<Value> {
    if pl::lt(len, &n(1)) || pl::gt(len, &n(8)) {
        return Ok(pl::s("<err>"));
    }
    // read high byte and check for ST1201 special values (>= 0xc8)
    let end = pl::add(pos, len);
    let mut pos = pos.clone();
    let mut raw = call(it, "Get8u", vec![data_pt.clone(), pos.clone()])?;
    pos = pl::add(&pos, &n(1));
    let r = raw.to_i64();
    if r >= 0xc8 {
        if r == 0xc8 {
            return Ok(pl::s("+inf"));
        }
        if r == 0xe8 {
            return Ok(pl::s("-inf"));
        }
        if (r & 0xf8) == 0xd0 {
            return Ok(pl::s("NaN")); // Quiet/Signaling NaN
        }
        if (r & 0xf8) == 0xf0 {
            return Ok(pl::s("undef"));
        }
        return Ok(pl::s("<reserved>"));
    }
    // add the remaining bytes of the unsigned integer
    while pl::lt(&pos, &end) {
        let b = call(it, "Get8u", vec![data_pt.clone(), pos.clone()])?;
        pos = pl::add(&pos, &n(1));
        raw = pl::add(&pl::mul(&raw, &n(256)), &b);
    }
    // compute scaling factor: $scl = ceil(log2($max - $min))
    let dif = pl::sub(max, min);
    let mut scl = pl::int(&Value::Num(dif.to_f64().ln() / 2f64.ln()));
    if pl::lt(&ops::pow(&n(2), &scl), &dif) {
        scl = pl::add(&scl, &n(1)); // account for possible round-off errors
    }
    let rng = ops::pow(&n(2), &pl::add(&pl::sub(&scl, &pl::mul(&n(8), len)), &n(1)));
    // map to floating-point value (and round off values near zero)
    let mut val = pl::add(min, &pl::mul(&rng, &raw));
    if pl::lt(min, &n(0)) && pl::gt(max, &n(0)) && pl::lt(&pl::abs(&val), &pl::mul(&Value::Num(0.5), &rng)) {
        val = n(0);
    }
    Ok(val)
}

/// Process KLV (Key-Length-Value) metadata
/// Inputs: 0) ExifTool ref, 1) dirInfo ref, 2) tag table ref
/// Returns: 1 if anything was extracted (and sets $$et{FoundKLV})
pub fn process_klv(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, dir_info, tag_table_ptr) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    let data_pt = dir_info.get("DataPt");
    let dir_start = dir_info.get("DirStart");
    let dir_end = pl::add(&dir_start, &dir_info.get("DirLen"));
    let verbose = et.path(&["OPTIONS", "Verbose"]);
    let mut rtn_val = n(0);

    m(it, &et, "VerboseDir", vec![dir_info.get("DirName"), Value::Undef, dir_info.get("DirLen")])?;

    let def_signed = crate::runtime::lex_hash(it, MODULE, "defSigned");
    let def_format = crate::runtime::lex_hash(it, MODULE, "defFormat");
    let def_float = crate::runtime::lex_hash(it, MODULE, "defFloat");
    let std_rng = crate::runtime::lex_hash(it, MODULE, "stdRng");

    // loop through KLV packets
    let mut pos = dir_start.clone();
    while pl::lt(&pos, &pl::sub(&dir_end, &n(1))) {
        let tag = read_beroid_v(it, &data_pt, &mut pos, &dir_end)?; // (increments $pos)
        if tag.is_undef() {
            break;
        }
        let mut len = call(it, "Get8u", vec![data_pt.clone(), pos.clone()])?;
        pos = pl::add(&pos, &n(1));
        if len.to_i64() & 0x80 != 0 {
            let nn = len.to_i64() & 0x7f;
            if pl::gt(&pl::add(&pos, &n(nn)), &dir_end) {
                break;
            }
            len = n(0);
            for _ in 1..=nn {
                let b = call(it, "Get8u", vec![data_pt.clone(), pos.clone()])?;
                pos = pl::add(&pos, &n(1));
                len = pl::add(&pl::mul(&len, &n(256)), &b);
            }
        }
        if pl::gt(&pl::add(&pos, &len), &dir_end) {
            break;
        }
        // best guess at decoding the value
        let mut val;
        let mut extra = Value::Undef;
        let mut tag_info = tag_table_ptr.get(tag.to_bytes());
        if !tag_info.truthy() {
            tag_info = Value::new_hash();
        }
        let mut format = tag_info.get("Format");
        if !format.truthy() {
            format = if tag_info.get("Signed").truthy() { def_signed.get(len.to_bytes()) } else { def_format.get(len.to_bytes()) };
        } else if pl::str_eq(&format, "float") {
            format = def_float.get(len.to_bytes());
        }
        if !format.truthy() {
            // treat as string or binary data
            val = pl::substr(&data_pt.deref(), pos.to_i64(), Some(len.to_i64()));
            if !re(r"^[\t\n\r\x20-\x7e]*$", "").is_match(&val) {
                let dat = val.clone();
                val = pl::sref(dat);
            }
        } else if pl::str_eq(&format, "IMAPB") {
            val = read_imapb_v(it, &data_pt, &pos, &len, &tag_info.get("Min"), &tag_info.get("Max"))?;
        } else if pl::str_eq(&format, "BER-OID") {
            let mut p = pos.clone();
            val = read_beroid_v(it, &data_pt, &mut p, &pl::add(&pos, &len))?;
        } else if pl::str_eq(&format, "float16") {
            val = get_float16_v(it, &data_pt, &pos)?;
        } else {
            val = call(it, "ReadValue", vec![data_pt.clone(), pos.clone(), format.clone(), Value::Undef, len.clone()])?;
            if val.is_undef() {
                pos = pl::add(&pos, &len);
                continue;
            }
            let rng = std_rng.get(format.to_bytes());
            if !tag_info.get("Min").is_undef() && rng.truthy() && pl::length(&val).truthy() {
                // scale according to min/max values
                if pl::lt(&val, &rng.at(0)) {
                    val = pl::s("n/a"); // (0x80, 0x8000 and 0x80000000 are error values)
                } else {
                    let (min, max) = (tag_info.get("Min"), tag_info.get("Max"));
                    let q = pl::div(&pl::sub(&val, &rng.at(0)), &pl::sub(&rng.at(1), &rng.at(0)))?;
                    val = pl::add(&min, &pl::mul(&q, &pl::sub(&max, &min)));
                }
            }
        }
        if verbose.truthy() && !tag_info.get("Min").is_undef() {
            extra = pl::concat(&pl::concat(&pl::s(", Min="), &tag_info.get("Min")), &pl::concat(&pl::s(", Max="), &tag_info.get("Max")));
        }
        m(it, &et, "HandleTag", vec![tag_table_ptr.clone(), tag, val, pl::s("DataPt"), data_pt.clone(), pl::s("Start"), pos.clone(), pl::s("Size"), len.clone(), pl::s("Format"), format, pl::s("Extra"), extra])?;
        et.set("FoundKLV", n(1));
        rtn_val = n(1);
        pos = pl::add(&pos, &len);
    }
    ret(rtn_val)
}

/// Parse MISB metadata
/// Inputs: 0) ExifTool ref, 1) data ref, 2) tag table ref, 3) start offset
/// Returns: 1 if something was extracted, 0 otherwise
pub fn parse_misb(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, data_pt, tag_table_ptr, mut start) = (arg(&a, 0), arg(&a, 1), arg(&a, 2), arg(&a, 3));
    pl::at(854);
    let end = pl::length(&pl::sderef(&data_pt)?);
    et.set("FoundKLV", n(0));
    let mut rtn_val = n(0);
    let opts = et.get("OPTIONS");
    let unknown = opts.get("Unknown");
    let verbose = opts.get("Verbose");

    // increment document number in case we find any tags
    let dc = pl::add(&et.get("DOC_COUNT"), &n(1));
    et.set("DOC_COUNT", dc.clone());
    et.set("DOC_NUM", dc);
    et.set("INDENT", pl::concat(&et.get("INDENT"), &pl::s("| ")));

    if start.is_undef() {
        start = n(5);
    }
    // $start allows us to skip the 5-byte Metadata Access Unit Cell header
    // if necessary (ref 1 pg. 68).  Note that this header exists for stream
    // type 0x15 "Synchronized Metadata", but not for type 0x06 "Private Data".
    //   0 - int8u: metadata service ID (0x00)
    //   1 - int8u: sequence number (increments each packet)
    //   2 - int8u: 0x0f (bits: cell fragmentation 00, decoder config 0, random access 0, reserved 1111)
    //   3-4 - int16u: data length (ie. packet length - 5)
    let mut pos = start;
    while pl::lt(&pl::add(&pos, &n(16)), &end) {
        let key = pl::unpack1("H*", &pl::substr(&data_pt.deref(), pos.to_i64(), Some(16)))?;
        pos = pl::add(&pos, &n(16));
        let mut len = call(it, "Get8u", vec![data_pt.clone(), pos.clone()])?;
        pos = pl::add(&pos, &n(1));
        if len.to_i64() & 0x80 != 0 {
            // is this a BER long form integer? (Basic Encoding Rules)
            let nn = len.to_i64() & 0x7f;
            len = n(0);
            if pl::gt(&pl::add(&pos, &n(nn)), &end) {
                break;
            }
            for _ in 1..=nn {
                let b = call(it, "Get8u", vec![data_pt.clone(), pos.clone()])?;
                pos = pl::add(&pos, &n(1));
                len = pl::add(&pl::mul(&len, &n(256)), &b);
            }
        }
        let mut tag_info = tag_table_ptr.get(key.to_bytes());
        if tag_info.truthy() {
            // (so Segment and Amend tags will carry these family 1 group names)
            et.set("SET_GROUP1", tag_info.get("SetGroup1"));
        } else if verbose.truthy() || unknown.truthy() {
            tag_info = Value::new_hash();
            tag_info.set("Name", pl::concat(&pl::s("MISB_"), &key));
            // (byte 4 is 0x02 or 0x03 for a local set)
            if re(r"[\x02\x03]", "").is_match(&pl::substr(&data_pt.deref(), pos.to_i64() + 4, Some(1))) {
                let sd = Value::new_hash();
                sd.set("TagTable", pl::s("Image::ExifTool::MISB::Unknown"));
                tag_info.set("SubDirectory", sd);
            }
            let msg = pl::concat(&pl::concat(&pl::s("  [adding "), &tag_info.get("Name")), &pl::s("]\n"));
            m(it, &et, "VPrint", vec![n(0), msg])?;
            call(it, "AddTagToTable", vec![tag_table_ptr.clone(), key.clone(), tag_info.clone()])?;
        } else {
            // skip this record
            pos = pl::add(&pos, &len);
            continue;
        }
        if pl::gt(&pl::add(&pos, &len), &end) {
            let msg = pl::concat(&pl::concat(&et.get("INDENT"), &pl::s("(truncated record, ")), &pl::concat(&len, &pl::s(" bytes not available)\n")));
            m(it, &et, "VPrint", vec![n(0), msg])?;
            len = pl::sub(&end, &pos);
        }
        m(it, &et, "HandleTag", vec![tag_table_ptr.clone(), key, Value::Undef, pl::s("DataPt"), data_pt.clone(), pl::s("Start"), pos.clone(), pl::s("Size"), len.clone()])?;
        et.delete("SET_GROUP1");
        if et.get("FoundKLV").truthy() || !tag_info.get("SubDirectory").truthy() {
            rtn_val = n(1);
        }
        pos = pl::add(&pos, &len);
    }
    et.set("INDENT", pl::substr(&et.get("INDENT"), 0, Some(-2)));
    et.delete("DOC_NUM");
    if !rtn_val.truthy() {
        et.set("DOC_COUNT", pl::sub(&et.get("DOC_COUNT"), &n(1)));
    }
    ret(rtn_val)
}

pub fn register(it: &mut Interp) {
    it.define_native("Image::ExifTool::MISB::GetFloat16", get_float16);
    it.define_native("Image::ExifTool::MISB::ReadBEROID", read_beroid);
    it.define_native("Image::ExifTool::MISB::ReadIMAPB", read_imapb);
    it.define_native("Image::ExifTool::MISB::ProcessKLV", process_klv);
    it.define_native("Image::ExifTool::MISB::ParseMISB", parse_misb);
}
