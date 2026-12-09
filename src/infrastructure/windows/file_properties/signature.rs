//! The Authenticode signature embedded in a file, for the Digital Signatures
//! tab. Windows checks it offline: no revocation lookups, no certificate
//! downloads.
use super::wide;
use std::path::Path;
use windows::core::{GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Cryptography::{
    CertGetNameStringW, CryptFindOIDInfo, CERT_CONTEXT, CERT_NAME_ISSUER_FLAG,
    CERT_NAME_SIMPLE_DISPLAY_TYPE, CRYPT_HASH_ALG_OID_GROUP_ID, CRYPT_OID_INFO_OID_KEY,
};
use windows::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    CRYPT_PROVIDER_SGNR, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_DATA_PROVIDER_FLAGS, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL,
    WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};

/// Answers meaning there is nothing to show: no signature, or a kind of
/// file Authenticode does not cover.
const UNSIGNED: [HRESULT; 3] = [
    HRESULT(0x800B_0100_u32 as i32), // TRUST_E_NOSIGNATURE
    HRESULT(0x800B_0003_u32 as i32), // TRUST_E_SUBJECT_FORM_UNKNOWN
    HRESULT(0x800B_0001_u32 as i32), // TRUST_E_PROVIDER_UNKNOWN
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    /// Windows' reason, in the system language.
    Untrusted(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub subject: String,
    pub issued_by: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedSignature {
    pub trust: Trust,
    pub certificate: Option<Certificate>,
    /// The signature's hash algorithm, by Windows' name for it ("sha256").
    pub hash_algorithm: Option<String>,
    /// When a timestamp authority countersigned, as FILETIME ticks (UTC).
    pub countersigned_at: Option<u64>,
}

/// `None` for a file without an embedded signature.
pub fn inspect(path: &Path) -> Option<EmbeddedSignature> {
    let check = TrustCheck::run(path);
    if UNSIGNED.contains(&check.status) {
        return None;
    }
    let trust = if check.status.is_ok() {
        Trust::Trusted
    } else {
        Trust::Untrusted(windows::core::Error::from(check.status).message())
    };
    // SAFETY: the check's state stays open until `check` is dropped, after
    // everything below has been read from it.
    let signer = unsafe { check.signer() };
    Some(EmbeddedSignature {
        trust,
        certificate: signer.and_then(|signer| unsafe { certificate_of(signer) }),
        hash_algorithm: signer.and_then(|signer| unsafe { hash_algorithm_of(signer) }),
        countersigned_at: signer.and_then(|signer| unsafe { countersigned_at(signer) }),
    })
}

/// One WinVerifyTrust verification, whose state is released when dropped.
struct TrustCheck {
    status: HRESULT,
    data: Box<WINTRUST_DATA>,
    // Referenced by `data` until the state is released.
    _file: Box<WINTRUST_FILE_INFO>,
    _path: Vec<u16>,
}

impl TrustCheck {
    fn run(path: &Path) -> Self {
        let path = wide::path(path);
        let mut file = Box::new(WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(path.as_ptr()),
            ..Default::default()
        });
        let data = Box::new(WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut *file },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WINTRUST_DATA_PROVIDER_FLAGS(WTD_CACHE_ONLY_URL_RETRIEVAL.0),
            ..Default::default()
        });
        let mut check = Self {
            status: HRESULT(0),
            data,
            _file: file,
            _path: path,
        };
        check.status = check.call();
        check
    }

    fn call(&mut self) -> HRESULT {
        let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        // SAFETY: `data` and the file information it points to are boxed and
        // outlive the state, which `Drop` releases.
        HRESULT(unsafe {
            WinVerifyTrust(
                HWND(INVALID_HANDLE_VALUE.0),
                &mut action,
                std::ptr::from_mut(&mut *self.data).cast(),
            )
        })
    }

    /// The first signer, while the state is open.
    /// SAFETY: the returned reference must not outlive `self`.
    unsafe fn signer(&self) -> Option<&CRYPT_PROVIDER_SGNR> {
        let state: HANDLE = self.data.hWVTStateData;
        // SAFETY: a state from WTD_STATEACTION_VERIFY, not yet closed.
        unsafe {
            let provider = WTHelperProvDataFromStateData(state);
            if provider.is_null() {
                return None;
            }
            WTHelperGetProvSignerFromChain(provider, 0, false, 0).as_ref()
        }
    }
}

impl Drop for TrustCheck {
    fn drop(&mut self) {
        self.data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = self.call();
    }
}

/// SAFETY: `signer` must belong to an open verification state.
unsafe fn certificate_of(signer: &CRYPT_PROVIDER_SGNR) -> Option<Certificate> {
    if signer.csCertChain == 0 || signer.pasCertChain.is_null() {
        return None;
    }
    // SAFETY: the chain has at least one element; its context outlives the state.
    let leaf = unsafe { (*signer.pasCertChain).pCert };
    if leaf.is_null() {
        return None;
    }
    // SAFETY: a valid certificate context.
    unsafe {
        Some(Certificate {
            subject: display_name(leaf, 0)?,
            issued_by: display_name(leaf, CERT_NAME_ISSUER_FLAG).unwrap_or_default(),
        })
    }
}

/// The certificate's simple display name, or its issuer's with
/// `CERT_NAME_ISSUER_FLAG`; first asked for its length.
/// SAFETY: `certificate` must be a valid certificate context.
unsafe fn display_name(certificate: *const CERT_CONTEXT, flags: u32) -> Option<String> {
    // SAFETY: a valid context; the first call only measures.
    let length = unsafe {
        CertGetNameStringW(
            certificate,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            flags,
            None,
            None,
        )
    };
    if length <= 1 {
        return None;
    }
    let mut name = vec![0u16; length as usize];
    // SAFETY: the buffer has the measured length.
    unsafe {
        CertGetNameStringW(
            certificate,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            flags,
            None,
            Some(&mut name),
        )
    };
    Some(wide::until_nul(&name))
}

/// Windows' own name for the signer's hash algorithm, from its OID table.
/// SAFETY: `signer` must belong to an open verification state.
unsafe fn hash_algorithm_of(signer: &CRYPT_PROVIDER_SGNR) -> Option<String> {
    if signer.psSigner.is_null() {
        return None;
    }
    // SAFETY: the signer information lives as long as the state.
    let oid = unsafe { (*signer.psSigner).HashAlgorithm.pszObjId };
    if oid.is_null() {
        return None;
    }
    // SAFETY: a NUL-terminated OID; the returned entry is static.
    unsafe {
        let entry = CryptFindOIDInfo(
            CRYPT_OID_INFO_OID_KEY,
            oid.0.cast(),
            CRYPT_HASH_ALG_OID_GROUP_ID,
        )
        .as_ref()?;
        entry.pwszName.to_string().ok()
    }
}

/// SAFETY: `signer` must belong to an open verification state.
unsafe fn countersigned_at(signer: &CRYPT_PROVIDER_SGNR) -> Option<u64> {
    if signer.csCounterSigners == 0 || signer.pasCounterSigners.is_null() {
        return None;
    }
    // SAFETY: at least one countersigner.
    let FILETIME {
        dwLowDateTime,
        dwHighDateTime,
    } = unsafe { (*signer.pasCounterSigners).sftVerifyAsOf };
    let ticks = (u64::from(dwHighDateTime) << 32) | u64::from(dwLowDateTime);
    (ticks != 0).then_some(ticks)
}

#[cfg(test)]
mod tests {
    use super::{inspect, Trust};
    use std::path::Path;

    #[test]
    fn a_plain_text_file_has_no_signature() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("notes.txt");
        std::fs::write(&file, b"plain text").unwrap();
        assert_eq!(inspect(&file), None);
    }

    /// Most Windows programs are catalog-signed; these Microsoft programs
    /// carry their own signature. The first one present must verify and name
    /// its signer, hash algorithm and timestamp.
    #[test]
    fn a_program_with_its_own_signature_is_read_in_full() {
        let candidates = [
            r"C:\Windows\System32\MRT.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ];
        let Some(signature) = candidates
            .iter()
            .map(Path::new)
            .filter(|path| path.exists())
            .find_map(inspect)
        else {
            return;
        };
        assert_eq!(signature.trust, Trust::Trusted);
        assert!(!signature.certificate.unwrap().subject.is_empty());
        let algorithm = signature.hash_algorithm.unwrap();
        assert!(algorithm.starts_with("sha"), "{algorithm}");
        assert!(signature.countersigned_at.is_some());
    }
}
