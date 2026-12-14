// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;
#[test]
fn trp_v1_published_vectors_round_trip() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../../tests/trp-v1-vectors.json")).unwrap();
    let mut all = Vec::new();
    for case in &cases {
        let header = case["header"].as_str().unwrap();
        let mut bytes: Vec<_> = (0..24)
            .step_by(2)
            .map(|i| u8::from_str_radix(&header[i..i + 2], 16).unwrap())
            .collect();
        let data: Vec<u8> = match case["payload"].as_str() {
            Some(s) => s.as_bytes().to_vec(),
            None => serde_json::from_value(case["bytes"].clone()).unwrap(),
        };
        bytes.extend_from_slice(&data);
        let f = Frame::read(&mut bytes.as_slice()).unwrap();
        assert_eq!(f.stream, case["stream"].as_u64().unwrap() as u32);
        assert_eq!(f.kind, case["kind"].as_u64().unwrap() as u8);
        assert_eq!(f.data, data);
        let mut encoded = Vec::new();
        f.write(&mut encoded).unwrap();
        assert_eq!(encoded, bytes);
        all.extend(bytes);
    }
    let mut r = all.as_slice();
    for _ in cases {
        Frame::read(&mut r).unwrap();
    }
    assert!(r.is_empty());
}

#[test]
fn frames_are_bounded_and_binary_safe() {
    let mut buffer = Vec::new();
    Frame::packet(7, INPUT, b"a\0\xff")
        .write(&mut buffer)
        .unwrap();
    let result = Frame::read(&mut buffer.as_slice()).unwrap();
    assert_eq!(result.stream, 7);
    assert_eq!(result.data, b"a\0\xff");
    for i in 0..buffer.len() {
        assert!(Frame::read(&mut &buffer[..i]).is_err())
    }
    buffer[8] = 1;
    assert!(Frame::read(&mut buffer.as_slice()).is_err());
    assert!(!valid_size(&[0; 8]));
    assert!(!valid_size(&[255; 8]));
    assert!(valid_size(&[24, 0, 80, 0, 0, 0, 0, 0]));
}
