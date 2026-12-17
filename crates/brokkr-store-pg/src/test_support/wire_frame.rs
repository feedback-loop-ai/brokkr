//! PostgreSQL v3 wire-protocol frame builders/readers shared by unit tests
//! and the `test-support` mock server.

use std::io::{Read, Write};
use std::net::TcpStream;

pub(crate) fn try_send_frame(stream: &mut TcpStream, tag: u8, payload: &[u8]) -> bool {
    let mut buf = Vec::with_capacity(payload.len() + 5);
    buf.push(tag);
    buf.extend_from_slice(&((payload.len() + 4) as i32).to_be_bytes());
    buf.extend_from_slice(payload);
    stream.write_all(&buf).is_ok()
}

pub(crate) fn send_frame(stream: &mut TcpStream, tag: u8, payload: &[u8]) {
    assert!(try_send_frame(stream, tag, payload), "write server frame");
}

pub(crate) fn read_startup(stream: &mut TcpStream) -> Vec<u8> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).expect("read startup len");
    let len = u32::from_be_bytes(len_buf) as usize;
    let mut body = vec![0u8; len - 4];
    stream.read_exact(&mut body).expect("read startup body");
    body
}

pub(crate) fn read_client_frame(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    if stream.read_exact(&mut hdr).is_err() {
        return None;
    }
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    let mut body = vec![0u8; len - 4];
    stream
        .read_exact(&mut body)
        .expect("read client frame body");
    Some((hdr[0], body))
}

pub(crate) fn error_payload(sqlstate: &str, msg: &str, constraint: Option<&str>) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(b'S');
    out.extend_from_slice(b"ERROR\0");
    out.push(b'C');
    out.extend_from_slice(sqlstate.as_bytes());
    out.push(0);
    out.push(b'M');
    out.extend_from_slice(msg.as_bytes());
    out.push(0);
    if let Some(c) = constraint {
        out.push(b'n');
        out.extend_from_slice(c.as_bytes());
        out.push(0);
    }
    out.push(0);
    out
}

pub(crate) fn data_row_payload(cols: &[Option<&str>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(cols.len() as i16).to_be_bytes());
    for col in cols {
        match col {
            None => out.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(s) => {
                out.extend_from_slice(&(s.len() as i32).to_be_bytes());
                out.extend_from_slice(s.as_bytes());
            }
        }
    }
    out
}

pub(crate) fn row_description_payload(col_count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(col_count as i16).to_be_bytes());
    for i in 0..col_count {
        out.extend_from_slice(format!("c{i}").as_bytes());
        out.push(0);
        out.extend_from_slice(&0i32.to_be_bytes());
        out.extend_from_slice(&0i16.to_be_bytes());
        out.extend_from_slice(&25i32.to_be_bytes());
        out.extend_from_slice(&(-1i16).to_be_bytes());
        out.extend_from_slice(&(-1i32).to_be_bytes());
        out.extend_from_slice(&0i16.to_be_bytes());
    }
    out
}
