//! Signing with the server's certificate, for configuration profiles that
//! Apple devices install (decision 44). A signed profile shows the server's
//! name as verified, and can't be changed on its way without that showing.
//!
//! The message is CMS signed data (RFC 5652), as Apple reads it: the content
//! inside, the server's certificate chain, and one signature over the
//! content's SHA-256 and type. The key never leaves rustls, which signs.

use rustls::SignatureScheme;
use rustls::sign::CertifiedKey;
use sha2::{Digest, Sha256, Sha384};
use yasna::models::ObjectIdentifier;
use yasna::{DERWriter, Tag};

const SIGNED_DATA: &[u64] = &[1, 2, 840, 113_549, 1, 7, 2];
const DATA: &[u64] = &[1, 2, 840, 113_549, 1, 7, 1];
const CONTENT_TYPE: &[u64] = &[1, 2, 840, 113_549, 1, 9, 3];
const MESSAGE_DIGEST: &[u64] = &[1, 2, 840, 113_549, 1, 9, 4];
const SHA256: &[u64] = &[2, 16, 840, 1, 101, 3, 4, 2, 1];
const SHA384: &[u64] = &[2, 16, 840, 1, 101, 3, 4, 2, 2];
const ECDSA_SHA256: &[u64] = &[1, 2, 840, 10_045, 4, 3, 2];
const ECDSA_SHA384: &[u64] = &[1, 2, 840, 10_045, 4, 3, 3];
const RSA_SHA256: &[u64] = &[1, 2, 840, 113_549, 1, 1, 11];

/// The schemes a server's key can sign with here, the first it can use.
const SCHEMES: &[SignatureScheme] = &[
    SignatureScheme::ECDSA_NISTP256_SHA256,
    SignatureScheme::ECDSA_NISTP384_SHA384,
    SignatureScheme::RSA_PKCS1_SHA256,
];

/// Signs `content` with `certified`'s key, as CMS signed data in DER that
/// carries the content and the certificate chain.
pub fn sign(certified: &CertifiedKey, content: &[u8]) -> Result<Vec<u8>, String> {
    let signer = certified
        .key
        .choose_scheme(SCHEMES)
        .ok_or("The server's certificate has a kind of key that can't sign profiles.")?;
    let scheme = signer.scheme();
    let (digest_oid, signature_oid, digest): (&[u64], &[u64], Vec<u8>) = match scheme {
        SignatureScheme::ECDSA_NISTP384_SHA384 => {
            (SHA384, ECDSA_SHA384, Sha384::digest(content).to_vec())
        }
        SignatureScheme::ECDSA_NISTP256_SHA256 => {
            (SHA256, ECDSA_SHA256, Sha256::digest(content).to_vec())
        }
        _ => (SHA256, RSA_SHA256, Sha256::digest(content).to_vec()),
    };
    let leaf = certified
        .cert
        .first()
        .ok_or("The server has no certificate.")?;
    let (issuer, serial) = issuer_and_serial(leaf.as_ref())?;

    // The signature covers the attributes as a SET, though the message
    // carries them tagged [0].
    let attributes = yasna::construct_der(|writer| {
        writer.write_set_of(|set| {
            set.next().write_sequence(|attribute| {
                attribute.next().write_oid(&oid(CONTENT_TYPE));
                attribute
                    .next()
                    .write_set(|values| values.next().write_oid(&oid(DATA)));
            });
            set.next().write_sequence(|attribute| {
                attribute.next().write_oid(&oid(MESSAGE_DIGEST));
                attribute
                    .next()
                    .write_set(|values| values.next().write_bytes(&digest));
            });
        });
    });
    let signature = signer
        .sign(&attributes)
        .map_err(|err| format!("The server couldn't sign the profile: {err}"))?;
    let mut tagged = attributes;
    tagged[0] = 0xa0;

    Ok(yasna::construct_der(|writer| {
        writer.write_sequence(|info| {
            info.next().write_oid(&oid(SIGNED_DATA));
            info.next().write_tagged(Tag::context(0), |writer| {
                writer.write_sequence(|signed| {
                    signed.next().write_u8(1);
                    signed
                        .next()
                        .write_set(|set| algorithm(set.next(), digest_oid, false));
                    signed.next().write_sequence(|inside| {
                        inside.next().write_oid(&oid(DATA));
                        inside
                            .next()
                            .write_tagged(Tag::context(0), |writer| writer.write_bytes(content));
                    });
                    signed
                        .next()
                        .write_tagged_implicit(Tag::context(0), |writer| {
                            writer.write_set_of(|set| {
                                for cert in &certified.cert {
                                    set.next().write_der(cert.as_ref());
                                }
                            });
                        });
                    signed.next().write_set(|signers| {
                        signers.next().write_sequence(|signer| {
                            signer.next().write_u8(1);
                            signer.next().write_sequence(|id| {
                                id.next().write_der(&issuer);
                                id.next().write_der(&serial);
                            });
                            algorithm(signer.next(), digest_oid, false);
                            signer.next().write_der(&tagged);
                            algorithm(signer.next(), signature_oid, signature_oid == RSA_SHA256);
                            signer.next().write_bytes(&signature);
                        });
                    });
                });
            });
        });
    }))
}

fn oid(parts: &[u64]) -> ObjectIdentifier {
    ObjectIdentifier::from_slice(parts)
}

/// An AlgorithmIdentifier, with NULL parameters where RSA wants them.
fn algorithm(writer: DERWriter<'_>, parts: &[u64], null: bool) {
    writer.write_sequence(|sequence| {
        sequence.next().write_oid(&oid(parts));
        if null {
            sequence.next().write_null();
        }
    });
}

/// The certificate's issuer and serial number, each as its own DER.
fn issuer_and_serial(certificate: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    yasna::parse_der(certificate, |reader| {
        reader.read_sequence(|cert| {
            let found = cert.next().read_sequence(|tbs| {
                // The version is there unless it's version 1.
                tbs.read_optional(|reader| {
                    reader.read_tagged(Tag::context(0), |reader| reader.read_der())
                })?;
                let serial = tbs.next().read_der()?;
                tbs.next().read_der()?;
                let issuer = tbs.next().read_der()?;
                for _ in 0..4 {
                    tbs.read_optional(|reader| reader.read_der())?;
                }
                // Anything after: issuer and subject IDs, extensions.
                while tbs.read_optional(|reader| reader.read_der())?.is_some() {}
                Ok((issuer, serial))
            })?;
            cert.next().read_der()?;
            cert.next().read_der()?;
            Ok(found)
        })
    })
    .map_err(|err| format!("The server couldn't read its certificate: {err}"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

    use super::*;

    fn certified(key: &rcgen::KeyPair, cert: &rcgen::Certificate) -> CertifiedKey {
        let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        // As the gateway's, until moving to aws-lc-rs is decided.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        CertifiedKey::from_der(vec![cert.der().clone()], der, &provider).unwrap()
    }

    /// Reads the message back as Apple would and checks the signature with
    /// the certificate's own key.
    fn check(
        message: &[u8],
        content: &[u8],
        cert: &CertificateDer<'_>,
        verify: &'static dyn ring::signature::VerificationAlgorithm,
    ) {
        let (inside, attributes, signature, certs) = yasna::parse_der(message, |reader| {
            reader.read_sequence(|info| {
                assert_eq!(info.next().read_oid()?, oid(SIGNED_DATA));
                info.next().read_tagged(Tag::context(0), |reader| {
                    reader.read_sequence(|signed| {
                        assert_eq!(signed.next().read_u8()?, 1);
                        signed.next().read_der()?;
                        let inside = signed.next().read_sequence(|inside| {
                            assert_eq!(inside.next().read_oid()?, oid(DATA));
                            inside
                                .next()
                                .read_tagged(Tag::context(0), |reader| reader.read_bytes())
                        })?;
                        let certs = signed
                            .next()
                            .read_tagged_implicit(Tag::context(0), |reader| {
                                reader.collect_set_of(|reader| reader.read_der())
                            })?;
                        let mut signers = signed.next().collect_set_of(|signer| {
                            signer.read_sequence(|signer| {
                                signer.next().read_u8()?;
                                signer.next().read_der()?;
                                signer.next().read_der()?;
                                let attributes = signer.next().read_der()?;
                                signer.next().read_der()?;
                                let signature = signer.next().read_bytes()?;
                                Ok((attributes, signature))
                            })
                        })?;
                        assert_eq!(signers.len(), 1);
                        let (attributes, signature) = signers.remove(0);
                        Ok((inside, attributes, signature, certs))
                    })
                })
            })
        })
        .unwrap();
        assert_eq!(inside, content);
        assert_eq!(certs, [cert.as_ref().to_vec()]);
        assert_eq!(attributes[0], 0xa0);
        let mut signed = attributes.clone();
        signed[0] = 0x31;
        let (sha256, sha384) = (Sha256::digest(content), Sha384::digest(content));
        assert!(
            attributes
                .windows(sha256.len())
                .any(|part| part == sha256.as_slice())
                || attributes
                    .windows(sha384.len())
                    .any(|part| part == sha384.as_slice()),
            "the attributes carry the content's digest"
        );
        ring::signature::UnparsedPublicKey::new(verify, public_key(cert))
            .verify(&signed, &signature)
            .expect("the signature checks out");
    }

    /// The certificate's public key.
    fn public_key(cert: &CertificateDer<'_>) -> Vec<u8> {
        yasna::parse_der(cert.as_ref(), |reader| {
            reader.read_sequence(|cert| {
                let key = cert.next().read_sequence(|tbs| {
                    tbs.read_optional(|reader| {
                        reader.read_tagged(Tag::context(0), |reader| reader.read_der())
                    })?;
                    for _ in 0..5 {
                        tbs.next().read_der()?;
                    }
                    let key = tbs.next().read_sequence(|info| {
                        info.next().read_der()?;
                        Ok(info.next().read_bitvec_bytes()?.0)
                    })?;
                    while tbs.read_optional(|reader| reader.read_der())?.is_some() {}
                    Ok(key)
                })?;
                cert.next().read_der()?;
                cert.next().read_der()?;
                Ok(key)
            })
        })
        .unwrap()
    }

    #[test]
    fn signs_with_the_servers_certificate() {
        let content = b"<?xml version=\"1.0\"?><plist/>";
        for (algorithm, verify) in [
            (
                &rcgen::PKCS_ECDSA_P256_SHA256,
                &ring::signature::ECDSA_P256_SHA256_ASN1,
            ),
            (
                &rcgen::PKCS_ECDSA_P384_SHA384,
                &ring::signature::ECDSA_P384_SHA384_ASN1,
            ),
        ] {
            let key = rcgen::KeyPair::generate_for(algorithm).unwrap();
            let cert = rcgen::CertificateParams::new(vec!["home.example.com".to_owned()])
                .unwrap()
                .self_signed(&key)
                .unwrap();
            let message = sign(&Arc::new(certified(&key, &cert)), content).unwrap();
            check(&message, content, cert.der(), verify);
        }
    }
}
