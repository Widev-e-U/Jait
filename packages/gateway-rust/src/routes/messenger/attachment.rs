use aws_lc_rs::{
    cipher::{AES_256, DecryptingKey, DecryptionContext, UnboundCipherKey},
    iv::FixedLength,
};
use base64::{Engine as _, engine::general_purpose};
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub(super) fn decrypt_attachment(ciphertext: &mut [u8], file: &Value) -> Option<()> {
    if file.get("v")?.as_str()? != "v2"
        || file.pointer("/key/kty")?.as_str()? != "oct"
        || file.pointer("/key/alg")?.as_str()? != "A256CTR"
    {
        return None;
    }
    let encoded_digest = file.pointer("/hashes/sha256")?.as_str()?;
    if encoded_digest.len() != 43 {
        return None;
    }
    let key = decode_matrix_base64::<32>(file.pointer("/key/k")?.as_str()?)?;
    let iv = decode_matrix_base64::<16>(file.get("iv")?.as_str()?)?;
    let digest = general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&*ciphertext));
    if !bool::from(digest.as_bytes().ct_eq(encoded_digest.as_bytes())) {
        return None;
    }
    let key = DecryptingKey::ctr(UnboundCipherKey::new(&AES_256, &key).ok()?).ok()?;
    key.decrypt(ciphertext, DecryptionContext::Iv128(FixedLength::from(iv)))
        .ok()?;
    Some(())
}

fn decode_matrix_base64<const N: usize>(encoded: &str) -> Option<[u8; N]> {
    if encoded.len() > N.div_ceil(3) * 4 {
        return None;
    }
    [
        &general_purpose::STANDARD,
        &general_purpose::STANDARD_NO_PAD,
        &general_purpose::URL_SAFE,
        &general_purpose::URL_SAFE_NO_PAD,
    ]
    .iter()
    .find_map(|engine| engine.decode(encoded).ok()?.try_into().ok())
}
