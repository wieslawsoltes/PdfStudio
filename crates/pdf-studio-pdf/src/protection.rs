//! Password protection is an output operation. Credentials are never part of a
//! command batch, document manifest, inspection result, or serialized settings.
use crate::{error::invalid, PdfError, Result};
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Document, EncryptionState, EncryptionVersion, Permissions};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};
use zeroize::Zeroizing;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProtectionOptions {
    pub print: bool,
    pub high_quality_print: bool,
    pub copy: bool,
    pub modify: bool,
    pub annotate: bool,
    pub fill_forms: bool,
    pub assemble: bool,
    pub encrypt_metadata: bool,
}
impl Default for ProtectionOptions {
    fn default() -> Self {
        Self {
            print: true,
            high_quality_print: true,
            copy: true,
            modify: false,
            annotate: true,
            fill_forms: true,
            assemble: false,
            encrypt_metadata: true,
        }
    }
}

pub(crate) fn save(
    doc: &Document,
    options: &ProtectionOptions,
    user: &str,
    owner: &str,
) -> Result<Vec<u8>> {
    if owner.is_empty() || owner.len() > 127 || user.len() > 127 {
        return Err(invalid(
            "Use an owner password and passwords of at most 127 UTF-8 bytes.",
        ));
    }
    if !user.is_empty() && user == owner {
        return Err(invalid("The open and permissions passwords must differ."));
    }
    let mut key = Zeroizing::new([0u8; 32]);
    getrandom::fill(key.as_mut())
        .map_err(|_| PdfError::Unsupported("secure random generation is unavailable".into()))?;
    let mut permissions = Permissions::COPYABLE_FOR_ACCESSIBILITY;
    for (enabled, flag) in [
        (options.print, Permissions::PRINTABLE),
        (
            options.print && options.high_quality_print,
            Permissions::PRINTABLE_IN_HIGH_QUALITY,
        ),
        (options.copy, Permissions::COPYABLE),
        (options.modify, Permissions::MODIFIABLE),
        (options.annotate, Permissions::ANNOTABLE),
        (options.fill_forms, Permissions::FILLABLE),
        (options.assemble, Permissions::ASSEMBLABLE),
    ] {
        if enabled {
            permissions |= flag;
        }
    }
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: options.encrypt_metadata,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: key.as_ref(),
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: owner,
        user_password: user,
        permissions,
    })
    .map_err(|error| invalid(format!("Password protection: {error}")))?;
    let mut output = doc.clone();
    output.encryption_state = None;
    output.trailer.remove(b"Encrypt");
    output.trailer = crate::checkpoint::plain_trailer(&output.trailer);
    output.prune_objects();
    output.version = "2.0".into();
    output.encrypt(&state)?;
    // R6 normalizes passwords with SASLprep before truncation. Distinct input
    // strings can therefore become the same credential, or become empty. Check
    // the exact security handler's normalization before returning any output.
    let algorithm = lopdf::encryption::PasswordAlgorithm::try_from(&output)?;
    let normalized_owner = Zeroizing::new(
        algorithm
            .sanitize_password(owner)
            .map_err(|error| invalid(format!("Password normalization: {error}")))?,
    );
    let normalized_user = Zeroizing::new(
        algorithm
            .sanitize_password(user)
            .map_err(|error| invalid(format!("Password normalization: {error}")))?,
    );
    if normalized_owner.is_empty()
        || (!user.is_empty() && normalized_user.is_empty())
        || normalized_owner.len() > 127
        || normalized_user.len() > 127
    {
        return Err(invalid("Passwords must remain nonempty and at most 127 UTF-8 bytes after Unicode normalization."));
    }
    if normalized_owner.as_slice() == normalized_user.as_slice() {
        return Err(invalid(
            "The open and permissions passwords become identical after Unicode normalization.",
        ));
    }
    let mut bytes = Vec::with_capacity(crate::checkpoint::serialized_len(&mut output)?);
    output.save_to(&mut bytes)?;
    Ok(bytes)
}
