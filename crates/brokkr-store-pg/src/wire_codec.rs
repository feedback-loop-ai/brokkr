//! Pure PostgreSQL v3 wire-frame encoding and decoding helpers.

use crate::wire::{proto, PgRow};
use crate::PgError;

pub(crate) fn push_cstr(buf: &mut Vec<u8>, text: &str) -> Result<(), PgError> {
    if text.as_bytes().contains(&0) {
        return Err(proto("NUL byte not allowed in PostgreSQL protocol string"));
    }
    buf.extend_from_slice(text.as_bytes());
    buf.push(0);
    Ok(())
}

pub(crate) fn checked_wire_len(len: usize, extra: usize) -> Result<i32, PgError> {
    len.checked_add(extra)
        .and_then(|total| i32::try_from(total).ok())
        .ok_or_else(|| PgError::Protocol("PostgreSQL wire length exceeds i32::MAX".into()))
}

pub(crate) fn write_frame(buf: &mut Vec<u8>, tag: u8, payload: &[u8]) -> Result<(), PgError> {
    let len = checked_wire_len(payload.len(), 4)?;
    buf.push(tag);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(payload);
    Ok(())
}

pub(crate) fn write_parse(wire: &mut Vec<u8>, sql: &str) -> Result<(), PgError> {
    let mut payload = Vec::with_capacity(sql.len() + 4);
    payload.push(0);
    push_cstr(&mut payload, sql)?;
    payload.extend_from_slice(&0i16.to_be_bytes());
    write_frame(wire, b'P', &payload)
}

pub(crate) fn write_bind(
    wire: &mut Vec<u8>,
    count: i16,
    params: &[Option<&str>],
) -> Result<(), PgError> {
    let mut payload = Vec::with_capacity(16 + params.len() * 8);
    payload.extend_from_slice(&[0, 0, 0, 0]);
    payload.extend_from_slice(&count.to_be_bytes());
    for param in params {
        match param {
            None => payload.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(val) => {
                let len = checked_wire_len(val.len(), 0)?;
                payload.extend_from_slice(&len.to_be_bytes());
                payload.extend_from_slice(val.as_bytes());
            }
        }
    }
    payload.extend_from_slice(&0i16.to_be_bytes());
    write_frame(wire, b'B', &payload)
}

fn read_i16(buf: &[u8], offset: usize) -> Result<i16, PgError> {
    let s = buf
        .get(offset..offset + 2)
        .ok_or_else(|| proto("truncated i16 in server frame"))?;
    Ok(i16::from_be_bytes([s[0], s[1]]))
}

pub(crate) fn read_i32(buf: &[u8], offset: usize) -> Result<i32, PgError> {
    let s = buf
        .get(offset..offset + 4)
        .ok_or_else(|| proto("truncated i32 in server frame"))?;
    Ok(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

pub(crate) fn parse_row_description(body: &[u8]) -> Result<usize, PgError> {
    let raw_count = read_i16(body, 0)?;
    let count = usize::try_from(raw_count)
        .map_err(|_| proto(format!("negative RowDescription column count {raw_count}")))?;
    let mut offset = 2usize;
    for _ in 0..count {
        parse_column_descriptor(body, &mut offset)?;
    }
    if offset != body.len() {
        return Err(proto("trailing bytes in RowDescription frame"));
    }
    Ok(count)
}

fn parse_column_descriptor(body: &[u8], offset: &mut usize) -> Result<(), PgError> {
    let nul_rel = body[*offset..]
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| proto("unterminated RowDescription column name"))?;
    let _name = std::str::from_utf8(&body[*offset..*offset + nul_rel])
        .map_err(|_| proto("non-UTF8 RowDescription column name"))?;
    *offset += nul_rel + 1;
    let desc = body
        .get(*offset..*offset + 18)
        .ok_or_else(|| proto("truncated RowDescription column descriptor"))?;
    let format_code = i16::from_be_bytes([desc[16], desc[17]]);
    if format_code != 0 {
        return Err(proto(format!(
            "unsupported RowDescription format code {format_code}"
        )));
    }
    *offset += 18;
    Ok(())
}

pub(crate) fn parse_data_row(body: &[u8]) -> Result<PgRow, PgError> {
    let raw_count = read_i16(body, 0)?;
    let count = usize::try_from(raw_count)
        .map_err(|_| proto(format!("negative DataRow column count {raw_count}")))?;
    let mut offset = 2usize;
    let mut columns = Vec::with_capacity(count);
    for _ in 0..count {
        let len = read_i32(body, offset)?;
        offset += 4;
        if len == -1 {
            columns.push(None);
        } else if len < 0 {
            return Err(proto(format!("invalid DataRow field length {len}")));
        } else {
            let end = offset + len as usize;
            let bytes = body
                .get(offset..end)
                .ok_or_else(|| proto("truncated DataRow field"))?;
            let text =
                String::from_utf8(bytes.to_vec()).map_err(|_| proto("non-UTF8 DataRow field"))?;
            columns.push(Some(text));
            offset = end;
        }
    }
    if offset != body.len() {
        return Err(proto("trailing bytes in DataRow frame"));
    }
    Ok(PgRow { columns })
}

pub(crate) fn parse_command_complete(body: &[u8]) -> Result<(String, u64), PgError> {
    let nul = body
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| proto("unterminated CommandComplete tag"))?;
    if nul + 1 != body.len() {
        return Err(proto("trailing bytes after CommandComplete NUL terminator"));
    }
    let tag =
        std::str::from_utf8(&body[..nul]).map_err(|_| proto("non-UTF8 CommandComplete tag"))?;
    let affected = tag
        .split_whitespace()
        .last()
        .and_then(|w| w.parse().ok())
        .unwrap_or(0);
    Ok((tag.to_string(), affected))
}

pub(crate) fn parse_error_response(body: &[u8]) -> PgError {
    let mut sqlstate = String::new();
    let mut message = String::new();
    let mut constraint = None;
    let mut i = 0;
    while i < body.len() {
        let code = body[i];
        if code == 0 {
            break;
        }
        i += 1;
        let end = body[i..]
            .iter()
            .position(|&b| b == 0)
            .map_or(body.len(), |pos| i + pos);
        let value = String::from_utf8_lossy(&body[i..end]).into_owned();
        match code {
            b'C' => sqlstate = value,
            b'M' => message = value,
            b'n' => constraint = Some(value),
            _ => {}
        }
        i = (end + 1).min(body.len());
    }
    PgError::Server {
        sqlstate,
        message,
        constraint,
    }
}
