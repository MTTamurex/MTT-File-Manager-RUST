//! Embedded Authenticode signature of a file. Never goes to the network.
use super::wide;
use std::path::Path;
use windows::core::{GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_DATA_PROVIDER_FLAGS, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL,
    WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};

const TRUST_E_NOSIGNATURE: HRESULT = HRESULT(0x800B_0100_u32 as i32);
const TRUST_E_SUBJECT_FORM_UNKNOWN: HRESULT = HRESULT(0x800B_0003_u32 as i32);
const TRUST_E_PROVIDER_UNKNOWN: HRESULT = HRESULT(0x800B_0001_u32 as i32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Valid,
    /// Signed, but the signature does not verify; the text says why.
    Invalid(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureInfo {
    pub verdict: Verdict,
    pub signer: Option<String>,
    pub issuer: Option<String>,
    /// "sha256", "sha1"…, as Windows names the digest algorithm.
    pub digest: Option<&'static str>,
    /// FILETIME ticks (UTC) of the countersignature timestamp.
    pub timestamp: Option<u64>,
}

/// `None` when the file carries no embedded signature.
pub fn read(path: &Path) -> Option<SignatureInfo> {
    let name = wide::path(path);
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        hFile: HANDLE::default(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WINTRUST_DATA_PROVIDER_FLAGS(WTD_CACHE_ONLY_URL_RETRIEVAL.0),
        ..WINTRUST_DATA::default()
    };
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` and `file` stay alive and pinned until the CLOSE call below.
    let status = HRESULT(unsafe {
        WinVerifyTrust(
            HWND(INVALID_HANDLE_VALUE.0),
            &mut action,
            std::ptr::from_mut(&mut data).cast(),
        )
    });
    let result = if [
        TRUST_E_NOSIGNATURE,
        TRUST_E_SUBJECT_FORM_UNKNOWN,
        TRUST_E_PROVIDER_UNKNOWN,
    ]
    .contains(&status)
    {
        None
    } else {
        // SAFETY: the state handle is valid until CLOSE.
        let mut info = unsafe { signer_details(data.hWVTStateData) };
        info.verdict = if status.is_ok() {
            Verdict::Valid
        } else {
            Verdict::Invalid(windows::core::Error::from(status).message())
        };
        Some(info)
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: releases the state allocated by the VERIFY call.
    unsafe {
        WinVerifyTrust(
            HWND(INVALID_HANDLE_VALUE.0),
            &mut action,
            std::ptr::from_mut(&mut data).cast(),
        );
    }
    result
}

/// SAFETY: `state` must be a live WinVerifyTrust state handle.
unsafe fn signer_details(state: HANDLE) -> SignatureInfo {
    let mut info = SignatureInfo {
        verdict: Verdict::Valid,
        signer: None,
        issuer: None,
        digest: None,
        timestamp: None,
    };
    let provider = unsafe { WTHelperProvDataFromStateData(state) };
    if provider.is_null() {
        return info;
    }
    let signer = unsafe { WTHelperGetProvSignerFromChain(provider, 0, false, 0) };
    if signer.is_null() {
        return info;
    }
    let signer = unsafe { &*signer };
    if signer.csCertChain > 0 && !signer.pasCertChain.is_null() {
        let certificate = unsafe { (*signer.pasCertChain).pCert };
        if !certificate.is_null() {
            info.signer = unsafe { certificate_name(certificate, 0) };
            info.issuer = unsafe { certificate_name(certificate, 1) };
        }
    }
    if !signer.psSigner.is_null() {
        let oid = unsafe { (*signer.psSigner).HashAlgorithm.pszObjId };
        if !oid.is_null() {
            info.digest = unsafe { oid.to_string() }
                .ok()
                .and_then(|oid| digest_name(&oid));
        }
    }
    info.timestamp = (signer.csCounterSigners > 0 && !signer.pasCounterSigners.is_null())
        .then(|| filetime_ticks(unsafe { (*signer.pasCounterSigners).sftVerifyAsOf }))
        .filter(|&ticks| ticks != 0);
    info
}

pub(crate) fn digest_name(oid: &str) -> Option<&'static str> {
    Some(match oid {
        "1.2.840.113549.2.5" => "md5",
        "1.3.14.3.2.26" => "sha1",
        "2.16.840.1.101.3.4.2.1" => "sha256",
        "2.16.840.1.101.3.4.2.2" => "sha384",
        "2.16.840.1.101.3.4.2.3" => "sha512",
        _ => return None,
    })
}

/// `flags` 1 = CERT_NAME_ISSUER_FLAG.
/// SAFETY: `certificate` must be a valid certificate context.
unsafe fn certificate_name(
    certificate: *const windows::Win32::Security::Cryptography::CERT_CONTEXT,
    flags: u32,
) -> Option<String> {
    let mut buffer = [0u16; 256];
    let length = unsafe {
        CertGetNameStringW(
            certificate,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            flags,
            None,
            Some(&mut buffer),
        )
    };
    (length > 1).then(|| wide::until_nul(&buffer))
}

fn filetime_ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}
