//! A FLAC sound decoded for a host (`zuri_file_sound_flac`): the fixture is examples/assets/click.wav
//! made FLAC (by `flac --best`), so its samples are the WAV's.
#![cfg(feature = "flac")]

use std::path::PathBuf;
use zuri::*;
use zuri_core::{format, json};

#[test]
fn a_flac_sound_decodes_to_the_samples_it_was_made_from() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let src = r#"{ "zuri": 1, "children": [ { "type": "AudioAsset", "name": "flac", "bytes": "@integrations/unity/Tests~/Fixtures/click.flac" },
      { "type": "AudioAsset", "name": "wav", "bytes": "@examples/assets/click.wav" }, { "type": "Artboard", "width": 1, "height": 1 } ] }"#;
    let objects = json::compile(src, &|path| std::fs::read(root.join(path)).map_err(|e| zuri_core::Error(e.to_string()))).unwrap();
    let bytes = format::write(&objects, 0).unwrap();
    unsafe {
        let file = zuri_file_load(bytes.as_ptr(), bytes.len());
        let (flac, wav) = (zuri_file_sound_id(file, 0), zuri_file_sound_id(file, 1));
        let (mut rate, mut channels) = (0, 0);
        let n = zuri_file_sound_flac(file, flac, std::ptr::null_mut(), 0, &mut rate, &mut channels);
        assert_eq!((n, rate, channels), (1323, 22050, 1));
        let mut samples = vec![0f32; n];
        assert_eq!(zuri_file_sound_flac(file, flac, samples.as_mut_ptr(), n, std::ptr::null_mut(), std::ptr::null_mut()), n);
        // The WAV's 16-bit samples, after its 44-byte header.
        let mut len = 0;
        let wav_bytes = std::slice::from_raw_parts(zuri_file_sound_bytes(file, wav, &mut len), len);
        let pcm: Vec<f32> = wav_bytes[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        assert_eq!(samples, pcm);
        // A sound that is no FLAC (the WAV), and one that is not there: none.
        assert_eq!(zuri_file_sound_flac(file, wav, std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut()), 0);
        assert_eq!(zuri_file_sound_flac(file, 999, std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut()), 0);
        zuri_file_free(file);
    }
}

#[test]
fn a_flac_that_claims_more_than_it_has_is_counted() {
    // "fLaC" and a STREAMINFO: 44100 Hz, 8 channels, 16 bits, 2^36 - 1 frames; and no audio. A
    // host that believed it would ask for 2 TB.
    let mut flac = b"fLaC\x80\0\0\x22\x10\0\x10\0\0\0\0\0\0\0".to_vec();
    flac.extend((44100u64 << 44 | 7 << 41 | 15 << 36 | ((1 << 36) - 1)).to_be_bytes());
    flac.extend([0; 16]);
    let src = format!(r#"{{ "zuri": 1, "children": [ {{ "type": "AudioAsset", "name": "a", "bytes": "{}" }} ] }}"#, json::base64_encode(&flac));
    let bytes = format::write(&json::compile(&src, &|_| unreachable!()).unwrap(), 0).unwrap();
    unsafe {
        let file = zuri_file_load(bytes.as_ptr(), bytes.len());
        assert_eq!(zuri_file_sound_flac(file, zuri_file_sound_id(file, 0), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut()), 0);
        zuri_file_free(file);
    }
}
