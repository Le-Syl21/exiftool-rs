//! Image::ExifTool::Mini (Image/ExifTool/Mini.pm), ported sub by sub (see docs/port/PORTING.md).
//!
//! Read/write mif3 low-overhead SlimHEIF 'mini' information

use std::cell::RefCell;
use std::rc::Rc;

use crate::interp::eval::ER;
use crate::interp::{Interp, Want};
use crate::perl::Value;
use crate::pl::{self, arg, n};

const MODULE: &str = "Image::ExifTool::Mini";

/// `\$var` of a `my` scalar: a reference to a shared cell.
fn cell(v: Value) -> Rc<RefCell<Value>> {
    Rc::new(RefCell::new(v))
}

/// `$$h{k}` of a hash reference.
fn hget(h: &Value, k: &str) -> Value {
    h.get(k)
}

/// `$et->VPrint(0, MSG)`
fn vprint(it: &mut Interp, et: &Value, msg: Value) -> ER<()> {
    pl::method(it, et, "VPrint", vec![n(0), msg])?;
    Ok(())
}

/// `$et->Warn(MSG)`
fn warn(it: &mut Interp, et: &Value, msg: Value) -> ER<()> {
    pl::method(it, et, "Warn", vec![msg])?;
    Ok(())
}

/// String concatenation of several values.
fn cat(parts: &[&Value]) -> Value {
    let mut b: Vec<u8> = Vec::new();
    for p in parts {
        b.extend_from_slice(&p.to_bytes());
    }
    Value::bytes(b)
}

/// `eval { require MODULE }`: true if it loaded.
fn eval_require(it: &mut Interp, what: &str) -> ER<bool> {
    Ok(pl::eval_block(it, |it| crate::runtime::require(it, what))?.is_some())
}

//------------------------------------------------------------------------------
/// Get bits from current position in data block (most-significant bit first)
/// Inputs: 0) Bits object (Pos,DataPt,Vars,ExifTool), 1) number of bits to read,
///         2) tag id (undef to skip bits)
/// Returns: true on success and stores as tag in $$bits{Vars} and as an ExifTool
///          tag if the ExifTool element set in %$bits
pub fn get_bits(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (bits, num, id) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    pl::ret(get_bits_rs(it, &bits, num.to_i64(), &id)?)
}

fn get_bits_rs(it: &mut Interp, bits: &Value, mut num: i64, id: &Value) -> ER<Value> {
    let pos = hget(bits, "Pos").to_i64();
    pl::at(93);
    let data = pl::sderef(&hget(bits, "DataPt"))?.to_bytes();
    let end = (pos + num - 1).div_euclid(8); // end byte
    if end >= data.len() as i64 {
        bits.set("Error", n(1));
        return Ok(n(0));
    }
    let mut i = pos.div_euclid(8); // index to current byte in data block
    let mut b = pos - i * 8; // position of current bit (0=msb, 7=lsb)
    bits.set("Pos", n(pos + num));
    let byte_at = |i: i64| data.get(i as usize).map_or(0, |c| *c as i64);
    let mut byte = byte_at(i);
    let mut val: i64 = 0;
    loop {
        let mut nb = num;
        if nb + b > 8 {
            nb = 8 - b; // limit to num bits available in this byte
        }
        let mask = 0xff >> b;
        let shft = 8 - nb - b;
        val = (val << nb) | ((byte & mask) >> shft);
        num -= nb;
        if num == 0 {
            break;
        }
        i += 1;
        byte = byte_at(i); // get next byte
        b = 0;
    }
    if id.truthy() {
        bits.get_or_new_hash("Vars").set(id.to_bytes(), n(val));
        let et = hget(bits, "ExifTool");
        if et.truthy() {
            pl::method(it, &et, "HandleTag", vec![hget(bits, "Table"), id.clone(), n(val), pl::s("MakeTagInfo"), n(2)])?;
        }
    }
    Ok(n(1))
}

//------------------------------------------------------------------------------
/// Set bits at current position in data block (most-significant bit first)
/// Inputs: 0) Bits object (Pos,DataPt,Vars), 1) number of bits to set,
///         2) tag id (undef to zero bits)
/// Returns: true on success and writes the bit stream to DataPt
pub fn set_bits(_it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (bits, num, id) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    let mut num = num.to_i64();
    let pos = hget(&bits, "Pos").to_i64();
    let mut i = pos.div_euclid(8);
    let mut b = pos - i * 8;
    bits.set("Pos", n(pos + num));
    let data_pt = hget(&bits, "DataPt");
    pl::at(134);
    let mut data = pl::sderef(&data_pt)?.to_bytes().to_vec();
    let mut byte: i64 = if (i as usize) < data.len() { data[i as usize] as i64 } else { 0 };
    let val: i64 = if id.truthy() { hget(&bits, "Vars").get(id.to_bytes()).to_i64() } else { 0 };
    loop {
        let mut nb = num;
        if nb + b > 8 {
            nb = 8 - b; // num bits to write in this byte
        }
        num -= nb; // num bits remaining to write
        let mask = 0xff >> (8 - nb); // mask for bits to set
        // add bits to current byte
        byte |= ((val >> num) & mask) << (8 - nb - b);
        if (i as usize) < data.len() {
            data[i as usize] = byte as u8;
        } else {
            data.push(byte as u8);
        }
        if num == 0 {
            break;
        }
        i += 1;
        byte = 0;
        b = 0;
    }
    pl::set_deref(&data_pt, Value::bytes(data))?;
    pl::ret(n(1))
}

//------------------------------------------------------------------------------
/// Inflate data block
/// Inputs: 0) ExifTool ref, 1) block info ref (Name, DataPt, Start, Size)
/// Returns: true on success and updates block info, otherwise sets Size to 0
pub fn inflate(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, block) = (arg(&a, 0), arg(&a, 1));
    pl::ret(inflate_rs(it, &et, &block)?)
}

fn inflate_rs(it: &mut Interp, et: &Value, block: &Value) -> ER<Value> {
    if eval_require(it, "Compress::Zlib")? {
        let inflate = pl::call(it, "Compress::Zlib::inflateInit", vec![])?;
        if inflate.truthy() {
            let msg = cat(&[&et.get("INDENT"), &pl::s("[Inflating compressed "), &block.get("Name"), &pl::s("]\n")]);
            vprint(it, et, msg)?;
            if block.get("Start").truthy() {
                pl::at(168);
                let dat = pl::substr(&pl::sderef(&block.get("DataPt"))?, block.get("Start").to_i64(), Some(block.get("Size").to_i64()));
                block.set("DataPt", Value::ScalarRef(cell(dat)));
            }
            // (inflate() consumes its input, which is passed as an alias)
            let data_pt = block.get("DataPt");
            pl::at(171);
            let mut args = [pl::sderef(&data_pt)?];
            let r = pl::method_mut(it, &inflate, "inflate", &mut args, Want::List)?;
            pl::set_deref(&data_pt, args[0].clone())?;
            let (buff, stat) = (arg(&r, 0), arg(&r, 1));
            if pl::num_eq(&stat, &pl::call(it, "Compress::Zlib::Z_STREAM_END", vec![])?) {
                let l = pl::length(&buff);
                block.set("DataPt", Value::ScalarRef(cell(buff)));
                block.set("Start", n(0));
                block.set("Size", l);
                return Ok(n(1));
            }
        }
        warn(it, et, cat(&[&pl::s("Error inflating "), &block.get("Name")]))?;
    } else {
        warn(it, et, cat(&[&pl::s("Install Compress::Zlib to process compressed "), &block.get("Name")]))?;
    }
    block.set("Size", n(0));
    Ok(n(0))
}

//------------------------------------------------------------------------------
/// Deflate data block
/// Inputs: 0) ExifTool ref, 1) block info ref (Name, DataPt)
/// Returns: true on success and updates block DataPt
pub fn deflate(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, block) = (arg(&a, 0), arg(&a, 1));
    pl::ret(deflate_rs(it, &et, &block)?)
}

fn deflate_rs(it: &mut Interp, et: &Value, block: &Value) -> ER<Value> {
    if eval_require(it, "Compress::Zlib")? {
        let deflate = pl::call(it, "Compress::Zlib::deflateInit", vec![])?;
        if deflate.truthy() {
            let msg = cat(&[&et.get("INDENT"), &pl::s("[Deflating "), &block.get("Name"), &pl::s(" metadata]\n")]);
            vprint(it, et, msg)?;
            let mut buff = pl::method(it, &deflate, "deflate", vec![block.get("DataPt")])?;
            if !buff.is_undef() {
                let f = pl::method(it, &deflate, "flush", vec![])?;
                buff = pl::concat(&buff, &f);
                block.set("DataPt", Value::ScalarRef(cell(buff)));
                return Ok(n(1));
            }
        }
        warn(it, et, cat(&[&pl::s("Error deflating "), &block.get("Name")]))?;
    } else {
        warn(it, et, cat(&[&pl::s("Install Compress::Zlib to write compressed "), &block.get("Name")]))?;
    }
    Ok(n(0))
}

//------------------------------------------------------------------------------
/// Read SlimHEIC 'mini' box from mif3 file, or write 'mini' box header
/// Inputs: 0) ExifTool object ref, 1) dirInfo ref, 2) tag table ref
/// Returns: 1 on success
/// The dirInfo inputs are:
///   DataPt      - input 'mini' data or output when writing
///   HeaderOnly  - process only the header (not metadata chunks)
///   Vars        - input header variables for writing
///   BitsProc    - set to \&SetBits when writing
/// The dirInfo outputs are (returned only when HeaderOnly is set):
///   Vars        - bitstream header variable keyed by name
///   Offsets     - metadata chunk offsets (chunk 0 is the bitstream header)
///   Sizes       - metadata chunk sizes
pub fn process_mini(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, dir_info, tag_tbl) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    pl::ret(process_mini_rs(it, &et, &dir_info, &tag_tbl)?)
}

fn process_mini_rs(it: &mut Interp, et: &Value, dir_info: &Value, tag_tbl: &Value) -> ER<Value> {
    let data_pt = dir_info.get("DataPt");
    // `length($$dataPt)`
    let data_len = || -> ER<i64> { Ok(pl::sderef(&data_pt)?.to_bytes().len() as i64) };
    if !dir_info.get("HeaderOnly").truthy() {
        pl::at(228);
        let l = data_len()?;
        pl::method(it, et, "VerboseDir", vec![pl::s("Mini"), Value::Undef, n(l)])?;
    }
    // initialize "bits" object for reading bitstream
    let mut vars = dir_info.get("Vars");
    if !vars.truthy() {
        vars = Value::new_hash();
    }
    let bits = Value::new_hash();
    bits.set("DataPt", data_pt.clone());
    bits.set("Pos", n(0));
    bits.set("Table", tag_tbl.clone());
    bits.set("Vars", vars.clone());
    if !dir_info.get("HeaderOnly").truthy() {
        // need documentation for the msf3 mini box
        if et.get("FileType").eq_str("MSF3") {
            warn(it, et, pl::s("Can't yet read msf3 mini metadata"))?;
            return Ok(n(1));
        }
        bits.set("ExifTool", et.clone());
    }
    let proc_ = dir_info.get("BitsProc");
    // `&$proc($bits, $num, $id)`
    let prc = |it: &mut Interp, num: i64, id: Option<&str>| -> ER<bool> {
        let id = id.map_or(Value::Undef, pl::s);
        if proc_.truthy() {
            Ok(pl::call_code(it, &proc_, vec![bits.clone(), n(num), id], Want::Scalar)?.pop().unwrap_or_default().truthy())
        } else {
            Ok(get_bits_rs(it, &bits, num, &id)?.truthy())
        }
    };
    let v = |k: &str| vars.get(k);
    let vn = |k: &str, x: i64| pl::num_eq(&vars.get(k), &n(x));
    prc(it, 2, Some("mini_version"))?;
    prc(it, 1, Some("explicit_codec_types_flag"))?;
    prc(it, 1, Some("float_flag"))?;
    prc(it, 1, Some("full_range_flag"))?;
    prc(it, 1, Some("alpha_flag"))?;
    prc(it, 1, Some("explicit_cicp_flag"))?;
    prc(it, 1, Some("hdr_flag"))?;
    prc(it, 1, Some("icc_flag"))?;
    prc(it, 1, Some("exif_flag"))?;
    prc(it, 1, Some("xmp_flag"))?;
    prc(it, 2, Some("chroma_subsampling"))?;
    prc(it, 3, Some("orientation_minus1"))?;
    if !prc(it, 1, Some("large_dimensions_flag"))? {
        return Ok(n(0));
    }
    let dim = if v("large_dimensions_flag").truthy() { 15 } else { 7 };
    prc(it, dim, Some("width_minus1"))?;
    prc(it, dim, Some("height_minus1"))?;
    if vn("chroma_subsampling", 1) || vn("chroma_subsampling", 2) {
        prc(it, 1, None)?;
    }
    if vn("chroma_subsampling", 1) {
        prc(it, 1, None)?;
    }
    if v("float_flag").truthy() {
        prc(it, 2, Some("bit_depth_log2_minus4"))?;
    } else {
        prc(it, 1, Some("high_bit_depth_flag"))?;
        if v("high_bit_depth_flag").truthy() {
            prc(it, 3, Some("bit_depth_minus_9"))?;
        }
    }
    if v("alpha_flag").truthy() {
        prc(it, 1, Some("alpha_is_premultiplied"))?;
    }
    if v("explicit_cicp_flag").truthy() {
        prc(it, 8, Some("colour_primaries"))?;
        prc(it, 8, Some("transfer_characteristics"))?;
        if v("chroma_subsampling").truthy() {
            prc(it, 8, Some("matrix_coefficients"))?;
        }
    }
    if v("explicit_codec_types_flag").truthy() {
        prc(it, 32, Some("infe_type"))?;
        prc(it, 32, Some("codec_config_type"))?;
    }
    if v("hdr_flag").truthy() {
        prc(it, 1, Some("gainmap_flag"))?;
        if v("gainmap_flag").truthy() {
            let dim = if v("large_dimensions_flag").truthy() { 15 } else { 7 };
            prc(it, dim, Some("gainmap_width_minus1"))?;
            prc(it, dim, Some("gainmap_height_minus1"))?;
            prc(it, 8, Some("gainmap_matrix_coefficients"))?;
            prc(it, 1, Some("gainmap_full_range_flag"))?;
            prc(it, 2, Some("gainmap_chroma_subsampling"))?;
            if vn("gainmap_chroma_subsampling", 1) || vn("gainmap_chroma_subsampling", 2) {
                prc(it, 1, None)?;
            }
            if vn("gainmap_chroma_subsampling", 1) {
                prc(it, 1, None)?;
            }
            prc(it, 1, Some("gainmap_float_flag"))?;
            if v("gainmap_float_flag").truthy() {
                prc(it, 2, Some("gainmap_bit_depth_log2_minus4"))?;
            } else {
                prc(it, 1, Some("gainmap_high_bit_depth_flag"))?;
                if v("gainmap_high_bit_depth_flag").truthy() {
                    prc(it, 3, Some("gainmap_bit_depth_minus9"))?;
                }
            }
            prc(it, 1, Some("tmap_icc_flag"))?;
            prc(it, 1, Some("tmap_explicit_cicp_flag"))?;
            if v("tmap_explicit_cicp_flag").truthy() {
                prc(it, 8, Some("tmap_colour_primaries"))?;
                prc(it, 8, Some("tmap_transfer_characteristics"))?;
                prc(it, 8, Some("tmap_matrix_coefficients"))?;
                prc(it, 1, Some("tmap_full_range_flag"))?;
            }
        }
    }
    if v("icc_flag").truthy() || v("exif_flag").truthy() || v("xmp_flag").truthy() || v("gainmap_flag").truthy() {
        prc(it, 1, Some("large_metadata_flag"))?;
    } else {
        vars.set("large_metadata_flag", n(0));
    }
    prc(it, 1, Some("large_codec_config_flag"))?;
    prc(it, 1, Some("large_item_data_flag"))?;
    let metadata_size = if v("large_metadata_flag").truthy() { 20 } else { 10 };
    let codec_config_size = if v("large_codec_config_flag").truthy() { 12 } else { 3 };
    let item_data_size = if v("large_item_data_flag").truthy() { 28 } else { 15 };
    if v("icc_flag").truthy() {
        prc(it, metadata_size, Some("icc_data_size_minus1"))?;
    }
    if v("tmap_icc_flag").truthy() {
        prc(it, metadata_size, Some("tmap_icc_data_size_minus1"))?;
    }
    if v("gainmap_flag").truthy() {
        prc(it, metadata_size, Some("gainmap_metadata_size"))?;
        prc(it, item_data_size, Some("gainmap_item_data_size"))?;
        if v("gainmap_item_data_size").truthy() {
            prc(it, codec_config_size, Some("gainmap_item_codec_config_size"))?;
        }
    }
    prc(it, codec_config_size, Some("main_item_codec_config_size"))?;
    if !prc(it, item_data_size, Some("main_item_data_size_minus1"))? {
        return Ok(n(0));
    }
    if v("alpha_flag").truthy() {
        prc(it, item_data_size, Some("alpha_item_data_size"))?;
        if v("alpha_item_data_size").truthy() {
            prc(it, codec_config_size, Some("alpha_item_codec_config_size"))?;
        }
    }
    if v("exif_flag").truthy() || v("xmp_flag").truthy() {
        prc(it, 1, Some("exif_xmp_compressed_flag"))?;
    } else {
        vars.set("exif_xmp_compressed_flag", n(0));
    }
    if v("exif_flag").truthy() {
        prc(it, metadata_size, Some("exif_data_size_minus1"))?;
    }
    if v("xmp_flag").truthy() {
        prc(it, metadata_size, Some("xmp_data_size_minus1"))?;
    }
    let or0 = |x: Value| if x.truthy() { x } else { n(0) };
    let plus1 = |k: &str| if v(k).is_undef() { n(0) } else { pl::add(&v(k), &n(1)) };
    let sizes: Vec<Value> = vec![
        // chunk sizes
        n((hget(&bits, "Pos").to_i64() + 7).div_euclid(8)), // 0) header chunk
        v("main_item_codec_config_size"),                   // 1) main item codec config chunk
        or0(v("alpha_item_codec_config_size")),             // 2) alpha codec config chunk
        or0(v("gainmap_item_codec_config_size")),           // 3) gainmap coded config chunk
        plus1("icc_data_size_minus1"),                      // 4) icc profile chunk
        plus1("tmap_icc_data_size_minus1"),                 // 5) tmap icc chunk
        or0(v("gainmap_metadata_size")),                    // 6) gainmap metadata chunk
        or0(v("alpha_item_data_size")),                     // 7) alpha chunk
        or0(v("gainmap_item_data_size")),                   // 8) gainmap chunk
        pl::add(&v("main_item_data_size_minus1"), &n(1)),   // 9) main item data chunk
        plus1("exif_data_size_minus1"),                     // 10) exif chunk
        plus1("xmp_data_size_minus1"),                      // 11) xmp chunk
    ];
    // calculate chunk offsets
    let mut offsets: Vec<Value> = Vec::new();
    let mut offset = n(0);
    for sz in &sizes {
        offsets.push(offset.clone());
        offset = pl::add(&offset, sz);
    }
    // exit here if processing only the 'mini' bitstream header and return
    // information about the header variables and chunk Offsets and Sizes
    if dir_info.get("HeaderOnly").truthy() {
        dir_info.set("Vars", hget(&bits, "Vars"));
        let (last_off, last_size) = (offsets[offsets.len() - 1].clone(), sizes[sizes.len() - 1].clone());
        dir_info.set("Offsets", Value::new_array(offsets));
        dir_info.set("Sizes", Value::new_array(sizes));
        if !dir_info.get("BitsProc").truthy() {
            pl::at(366);
            let l = data_len()?;
            if !pl::num_eq(&pl::add(&last_off, &last_size), &n(l)) {
                return Ok(n(0));
            }
        }
        return Ok(n(1));
    }
    //
    // process the metadata chunks (icc, exif and xmp)
    //
    for tag_id in ["icc", "exif", "xmp"] {
        let tag_info = tag_tbl.get(tag_id);
        let i = tag_info.get("Index").to_i64(); // get chunk number in 'mini' box
        let (sz, off) = (sizes[i as usize].clone(), offsets[i as usize].clone());
        pl::at(376);
        if !(sz.truthy() && pl::le(&pl::add(&off, &sz), &n(data_len()?))) {
            continue;
        }
        let parms = Value::new_hash();
        parms.set("Name", tag_info.get("Name"));
        parms.set("DataPt", data_pt.clone());
        parms.set("Start", off);
        parms.set("Size", sz);
        if tag_info.get("Compressible").truthy() && v("exif_xmp_compressed_flag").truthy() && !inflate_rs(it, et, &parms)?.truthy() {
            continue;
        }
        et.set("PROCESSED", Value::new_hash()); // (bypass recursion protection)
        let mut args = vec![tag_tbl.clone(), pl::s(tag_id), Value::Undef];
        for k in ["Name", "DataPt", "Start", "Size"] {
            args.push(pl::s(k));
            args.push(parms.get(k));
        }
        pl::method(it, et, "HandleTag", args)?;
    }
    pl::at(389);
    if !pl::num_eq(&offset, &n(data_len()?)) {
        warn(it, et, pl::s("Unexpected mini box size"))?;
    }
    Ok(n(1))
}

//------------------------------------------------------------------------------
/// Write SlimHEIC 'mini' box
/// Inputs: 0) ExifTool object ref, 1) dirInfo ref, 2) tag table ref
/// Returns: 1 on success
pub fn write_mini(it: &mut Interp, a: Vec<Value>, _w: Want) -> ER<Vec<Value>> {
    let (et, dir_info, tag_tbl) = (arg(&a, 0), arg(&a, 1), arg(&a, 2));
    if !et.truthy() {
        return pl::ret(n(1)); // allow dummy access to autoload this package
    }
    let edit_dirs = et.get("EDIT_DIRS");
    if !edit_dirs.get("Mini").truthy() {
        return pl::ret_undef();
    }
    let add_dirs = et.get("ADD_DIRS");
    dir_info.set("HeaderOnly", n(1)); // read only the bitstream header
    if !process_mini_rs(it, &et, &dir_info, &tag_tbl)?.truthy() {
        warn(it, &et, pl::s("Format error in mif3 mini box"))?;
        return pl::ret_undef();
    }
    let data_pt = dir_info.get("DataPt");
    let vars = dir_info.get("Vars"); // header variable values
    let offsets = dir_info.get("Offsets"); // metadata chunk offsets
    let sizes = dir_info.get("Sizes"); // metadata chunk sizes
    let has = Value::new_hash();
    let was_compressed = vars.get("exif_xmp_compressed_flag");
    let mut is_compressed = was_compressed.clone();
    // set compressed flag according to Compress option setting
    let compress = et.path(&["OPTIONS", "Compress"]);
    if !compress.is_undef() {
        is_compressed = n(if compress.truthy() { 1 } else { 0 });
        vars.set("exif_xmp_compressed_flag", is_compressed.clone());
    }
    // set Orientation if specified
    let nv_hash = Value::ScalarRef(cell(Value::Undef));
    let main = pl::pkg_hash(it, &format!("{MODULE}::Main"));
    let val = pl::method(it, &et, "GetNewValue", vec![main.get("orientation_minus1"), nv_hash.clone()])?;
    if !val.is_undef() {
        let is_overwriting = pl::method(it, &et, "IsOverwriting", vec![nv_hash.deref(), vars.get("orientation_minus1")])?;
        if is_overwriting.truthy() && !pl::num_eq(&val, &vars.get("orientation_minus1")) {
            vars.set("orientation_minus1", val);
            et.set("CHANGED", pl::add(&et.get("CHANGED"), &n(1)));
        }
    }
    let mut max_size: i64 = if vars.get("large_metadata_flag").truthy() { 0x100000 } else { 0x400 };
    // `$isCompressed ne $wasCompressed`
    let compression_changed = |is_c: &Value| is_c.to_bytes() != was_compressed.to_bytes();
    // edit ICC, EXIF and XMP chunks
    // (this is fairly straightforward, but dealing with changing the compression
    //  flag and/or compression/decompression failures complicates things somewhat)
    for tag_id in ["icc", "exif", "xmp"] {
        let tag_info = tag_tbl.get(tag_id);
        let subdir = tag_info.get("SubDirectory");
        let name = tag_info.get("Name");
        let i = tag_info.get("Index").to_i64();
        let compressible = tag_info.get("Compressible").truthy();
        let mut edit_dir = edit_dirs.get(name.to_bytes());
        // edit this chunk if compressible and the compression changed
        if compressible && compression_changed(&is_compressed) {
            edit_dir = n(1);
        }
        if !(add_dirs.get(name.to_bytes()).truthy() || (sizes.at(i).truthy() && edit_dir.truthy())) {
            continue;
        }
        let old = cell(if sizes.at(i).truthy() {
            pl::at(442);
            pl::substr(&pl::sderef(&data_pt)?, offsets.at(i).to_i64(), Some(sizes.at(i).to_i64()))
        } else {
            pl::s("")
        });
        let old_pt = if compressible && was_compressed.truthy() && pl::length(&old.borrow()).truthy() {
            let block = Value::new_hash();
            block.set("Name", name.clone());
            block.set("DataPt", Value::ScalarRef(old.clone()));
            if !inflate_rs(it, &et, &block)?.truthy() {
                continue;
            }
            block.get("DataPt")
        } else {
            Value::ScalarRef(old.clone())
        };
        let tbl = pl::call(it, "Image::ExifTool::GetTagTable", vec![subdir.get("TagTable")])?;
        let d_info = Value::new_hash();
        d_info.set("DataPt", old_pt.clone());
        let old_changed = et.get("CHANGED");
        let mut new = Value::Undef;
        if edit_dirs.get(name.to_bytes()).truthy() {
            new = pl::method(it, &et, "WriteDirectory", vec![d_info, tbl, subdir.get("WriteProc")])?;
        }
        // re-use original data if nothing changed (eg. avoid unnecessary restructuring)
        if et.get("CHANGED").to_bytes() == old_changed.to_bytes() {
            new = old_pt.deref();
        }
        et.set("CHANGED", old_changed); // (we'll handle this later)
        if new.is_undef() || new.to_bytes() == old_pt.deref().to_bytes() {
            // the data for this chunk didn't change, so unless the
            // compression changed, just rewrite the original data
            if !(compressible && compression_changed(&is_compressed)) {
                continue;
            }
            // fall through using old data if necessary to change compression
            if new.is_undef() {
                new = old.borrow().clone();
            }
        }
        let new_cell = cell(new);
        let new_pt = if compressible && is_compressed.truthy() && pl::length(&new_cell.borrow()).truthy() {
            let block = Value::new_hash();
            block.set("DataPt", Value::ScalarRef(new_cell.clone()));
            block.set("Name", name.clone());
            if deflate_rs(it, &et, &block)?.truthy() {
                block.get("DataPt")
            } else {
                // write as uncompressed and reset compression flag
                is_compressed = n(0);
                vars.set("exif_xmp_compressed_flag", n(0));
                Value::ScalarRef(new_cell.clone()) // write uncompressed data
            }
        } else {
            Value::ScalarRef(new_cell.clone())
        };
        let new_len = pl::length(&new_pt.deref()).to_i64();
        if new_len > max_size {
            if new_len > 0x100000 {
                let str_ = if is_compressed.truthy() { "" } else { ", try using the Compress option" };
                warn(it, &et, cat(&[&name, &pl::s(&format!(" too large to write{str_}"))]))?;
                continue;
            }
            let msg = cat(&[&et.get("INDENT"), &pl::s("[Setting large_metadata_flag due to "), &name, &pl::s("]\n")]);
            vprint(it, &et, msg)?;
            vars.set("large_metadata_flag", n(1));
            max_size = 0x100000;
        }
        if new_len != 0 {
            vars.set(format!("{tag_id}_flag"), n(1));
            vars.set(format!("{tag_id}_data_size_minus1"), n(new_len - 1));
            sizes.set_at(i as usize, new_pt); // set size to new data ref
            if compressible {
                has.set(if is_compressed.truthy() { "Compressed" } else { "Uncompressed" }, n(1));
            }
        } else {
            vars.set(format!("{tag_id}_flag"), n(0));
            sizes.set_at(i as usize, n(0));
        }
        et.set("CHANGED", pl::add(&et.get("CHANGED"), &n(1))); // success!
    }
    if !et.get("CHANGED").truthy() {
        return pl::ret_undef(); // rewrite original data if nothing changed
    }
    // account for unedited EXIF or XMP in $has compression flags
    for i in [10, 11] {
        if sizes.at(i).is_ref() || !sizes.at(i).truthy() {
            continue;
        }
        // this chunk wasn't changed, so the compression state is same as original
        has.set(if was_compressed.truthy() { "Compressed" } else { "Uncompressed" }, n(1));
    }
    // verify the compression status of EXIF and XMP (it is possible to be
    // inconsistent if we had an inflate/deflate error in one of the types)
    if (has.get("Compressed").truthy() && !is_compressed.truthy()) || (has.get("Uncompressed").truthy() && is_compressed.truthy()) {
        pl::method(it, &et, "Error", vec![pl::s("Compression error when writing Mini box")])?;
    }
    // rebuild mini box header from $bits data
    let out_buff = cell(pl::s(""));
    dir_info.set("DataPt", Value::ScalarRef(out_buff.clone()));
    dir_info.set("BitsProc", Value::Code(it.sub_ref(&format!("{MODULE}::SetBits"))));
    if !process_mini_rs(it, &et, &dir_info, &tag_tbl)?.truthy() {
        return pl::ret_undef();
    }
    // add back all blocks (block 0 header is already there)
    let data = data_pt.deref();
    for i in 1..sizes.len() as i64 {
        // ($sizes holds the new data if it is scalar reference)
        let sz = sizes.at(i);
        let piece = if sz.is_ref() {
            sz.deref()
        } else {
            pl::substr(&data, offsets.at(i).to_i64(), Some(sz.to_i64()))
        };
        let cur = out_buff.borrow().clone();
        *out_buff.borrow_mut() = pl::concat(&cur, &piece);
    }
    let out = out_buff.borrow().clone();
    pl::ret(out)
}

pub fn register(it: &mut Interp) {
    it.define_native("Image::ExifTool::Mini::GetBits", get_bits);
    it.define_native("Image::ExifTool::Mini::SetBits", set_bits);
    it.define_native("Image::ExifTool::Mini::Inflate", inflate);
    it.define_native("Image::ExifTool::Mini::Deflate", deflate);
    it.define_native("Image::ExifTool::Mini::Process_mini", process_mini);
    it.define_native("Image::ExifTool::Mini::Write_mini", write_mini);
}
