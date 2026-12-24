#!/usr/bin/env python3
"""Deterministically derive a stable Android release signing keystore (PKCS#12)
from an existing high-entropy repository secret (e.g. LANLINK_SIGNING_KEY).

Why: GitHub Actions runners are ephemeral; without a stable signing certificate,
Gradle falls back to a freshly generated random debug keystore on every run,
causing Android package signature conflicts on upgrade/overwrite installs.

This script uses pure-Python stdlib (NIST P-256 + RFC 6979 deterministic ECDSA
+ fixed X.509 metadata) so every CI run with the same secret produces the EXACT
bit-for-bit identical X.509 certificate fingerprint, while keeping the signing
material strictly in ephemeral CI memory/temp storage (never committed to git).
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import hmac
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

# NIST P-256 (secp256r1) curve parameters
P = 0xFFFFFFFF00000001000000000000000000000000FFFFFFFFFFFFFFFFFFFFFFFF
A = P - 3
B = 0x5AC635D8AA3A93E7B3EBBD55769886BC651D06B0CC53B0F63BCE3C3E27D2604B
N = 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551
GX = 0x6B17D1F2E12C4247F8BCE6E563A440F277037D812DEB33A0F4A13945D898C296
GY = 0x4FE342E2FE1A7F9B8EE7EB4A7C0F9E162BCE33576B315ECECBB6406837BF51F5


def _point_add(p1: tuple[int, int] | None, p2: tuple[int, int] | None) -> tuple[int, int] | None:
    if p1 is None:
        return p2
    if p2 is None:
        return p1
    x1, y1 = p1
    x2, y2 = p2
    if x1 == x2:
        if (y1 + y2) % P == 0:
            return None
        lam = (3 * x1 * x1 + A) * pow(2 * y1, -1, P) % P
    else:
        lam = (y2 - y1) * pow(x2 - x1, -1, P) % P
    x3 = (lam * lam - x1 - x2) % P
    y3 = (lam * (x1 - x3) - y1) % P
    return (x3, y3)


def _scalar_mult(k: int, point: tuple[int, int]) -> tuple[int, int]:
    result: tuple[int, int] | None = None
    addend: tuple[int, int] | None = point
    while k > 0:
        if k & 1:
            result = _point_add(result, addend)
        addend = _point_add(addend, addend)
        k >>= 1
    assert result is not None
    return result


def _rfc6979_sign_p256(priv_d: int, msg_bytes: bytes) -> tuple[int, int]:
    """Deterministic ECDSA P-256 signature per RFC 6979 (HMAC-SHA256)."""
    h1 = hashlib.sha256(msg_bytes).digest()
    z = int.from_bytes(h1, "big")
    bx = priv_d.to_bytes(32, "big") + (z % N).to_bytes(32, "big")

    v = b"\x01" * 32
    k = b"\x00" * 32
    k = hmac.new(k, v + b"\x00" + bx, hashlib.sha256).digest()
    v = hmac.new(k, v, hashlib.sha256).digest()
    k = hmac.new(k, v + b"\x01" + bx, hashlib.sha256).digest()
    v = hmac.new(k, v, hashlib.sha256).digest()

    while True:
        v = hmac.new(k, v, hashlib.sha256).digest()
        cand = int.from_bytes(v, "big")
        if 1 <= cand < N:
            pt = _scalar_mult(cand, (GX, GY))
            r = pt[0] % N
            if r != 0:
                s = (pow(cand, -1, N) * (z + r * priv_d)) % N
                if s != 0:
                    if s > N // 2:
                        s = N - s
                    return (r, s)
        k = hmac.new(k, v + b"\x00", hashlib.sha256).digest()
        v = hmac.new(k, v, hashlib.sha256).digest()


# Minimal ASN.1 DER helpers
def _der_len(n: int) -> bytes:
    if n < 0x80:
        return bytes([n])
    enc = n.to_bytes((n.bit_length() + 7) // 8, "big")
    return bytes([0x80 | len(enc)]) + enc


def _der_tlv(tag: int, val: bytes) -> bytes:
    return bytes([tag]) + _der_len(len(val)) + val


def _der_seq(*items: bytes) -> bytes:
    return _der_tlv(0x30, b"".join(items))


def _der_set(*items: bytes) -> bytes:
    return _der_tlv(0x31, b"".join(items))


def _der_int(val: int) -> bytes:
    if val == 0:
        return _der_tlv(0x02, b"\x00")
    enc = val.to_bytes((val.bit_length() + 7) // 8, "big")
    if enc[0] & 0x80:
        enc = b"\x00" + enc
    return _der_tlv(0x02, enc)


def _der_oid(oid: str) -> bytes:
    parts = [int(x) for x in oid.split(".")]
    out = bytearray([40 * parts[0] + parts[1]])
    for p in parts[2:]:
        if p == 0:
            out.append(0)
        else:
            chunks = []
            while p > 0:
                chunks.append(p & 0x7F)
                p >>= 7
            chunks.reverse()
            for i, c in enumerate(chunks):
                out.append(c | (0x80 if i < len(chunks) - 1 else 0))
    return _der_tlv(0x06, bytes(out))


def _der_bit_string(data: bytes) -> bytes:
    return _der_tlv(0x03, b"\x00" + data)


def _der_utf8(s: str) -> bytes:
    return _der_tlv(0x0C, s.encode("utf-8"))


def _der_printable(s: str) -> bytes:
    return _der_tlv(0x13, s.encode("ascii"))


def _to_pem(label: str, der: bytes) -> str:
    b64 = base64.encodebytes(der).decode("ascii")
    return f"-----BEGIN {label}-----\n{b64}-----END {label}-----\n"


def _build_ec_private_key_der(priv_d: int, pub_uncompressed: bytes) -> bytes:
    # RFC 5915 ECPrivateKey wrapped inside PKCS#8 PrivateKeyInfo
    ec_priv = _der_seq(
        _der_int(1),
        _der_tlv(0x04, priv_d.to_bytes(32, "big")),
        _der_tlv(0xA0, _der_oid("1.2.840.10045.3.1.7")),  # secp256r1
        _der_tlv(0xA1, _der_bit_string(pub_uncompressed)),
    )
    alg_id = _der_seq(
        _der_oid("1.2.840.10045.2.1"),  # id-ecPublicKey
        _der_oid("1.2.840.10045.3.1.7"),  # prime256v1
    )
    return _der_seq(_der_int(0), alg_id, _der_tlv(0x04, ec_priv))


def _build_x509_cert_der(priv_d: int, pub_uncompressed: bytes) -> bytes:
    sig_alg = _der_seq(_der_oid("1.2.840.10045.4.3.2"))  # ecdsa-with-SHA256
    name = _der_seq(
        _der_set(_der_seq(_der_oid("2.5.4.6"), _der_printable("CN"))),
        _der_set(_der_seq(_der_oid("2.5.4.10"), _der_utf8("LanLink"))),
        _der_set(_der_seq(_der_oid("2.5.4.3"), _der_utf8("LanLink Android Release"))),
    )
    # Fixed 30-year validity (UTCTime for 2026, GeneralizedTime for 2056 per RFC 5280)
    validity = _der_seq(
        _der_tlv(0x17, b"260101000000Z"),
        _der_tlv(0x18, b"20560101000000Z"),
    )
    spki = _der_seq(
        _der_seq(
            _der_oid("1.2.840.10045.2.1"),
            _der_oid("1.2.840.10045.3.1.7"),
        ),
        _der_bit_string(pub_uncompressed),
    )
    # BasicConstraints (CA=FALSE) + KeyUsage (digitalSignature)
    ext_bc = _der_seq(
        _der_oid("2.5.29.19"),
        _der_tlv(0x01, b"\xff"),  # critical = TRUE
        _der_tlv(0x04, _der_seq()),
    )
    ext_ku = _der_seq(
        _der_oid("2.5.29.15"),
        _der_tlv(0x01, b"\xff"),  # critical = TRUE
        _der_tlv(0x04, _der_tlv(0x03, b"\x07\x80")),  # digitalSignature bit 0
    )
    extensions = _der_tlv(0xA3, _der_seq(ext_bc, ext_ku))

    tbs = _der_seq(
        _der_tlv(0xA0, _der_int(2)),  # version v3
        _der_int(0x4C616E4C696E6B01),  # fixed serial "LanLink\x01"
        sig_alg,
        name,
        validity,
        name,
        spki,
        extensions,
    )
    r, s = _rfc6979_sign_p256(priv_d, tbs)
    sig_val = _der_seq(_der_int(r), _der_int(s))
    return _der_seq(tbs, sig_alg, _der_bit_string(sig_val))


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True, type=Path, help="Output PKCS#12 keystore path")
    parser.add_argument("--alias", default="lanlink", help="Key alias inside keystore")
    parser.add_argument(
        "--expected-sha256",
        default=None,
        help="Optional expected X.509 certificate SHA-256 fingerprint (hex, colons optional); aborts on mismatch",
    )
    parser.add_argument("--password", default=None, help="Keystore & key password (legacy CLI flag)")
    parser.add_argument(
        "--password-env",
        default=None,
        help="Environment variable containing keystore & key password (preferred over --password)",
    )
    parser.add_argument(
        "--secret-env",
        default="LANLINK_SIGNING_KEY",
        help="Environment variable containing the repository signing secret",
    )
    args = parser.parse_args()

    password = (
        os.environ.get(args.password_env, "")
        if args.password_env
        else (args.password or "")
    )
    if not password:
        print("Error: keystore password must be supplied via --password-env or --password.", file=sys.stderr)
        return 1

    secret = os.environ.get(args.secret_env, "").strip()
    if not secret:
        print(f"Error: environment variable {args.secret_env} is empty.", file=sys.stderr)
        return 1

    openssl_bin = shutil.which("openssl")
    if not openssl_bin:
        print("Error: required executable 'openssl' was not found in PATH.", file=sys.stderr)
        return 1

    # Derive deterministic P-256 private scalar in [1, N-1]
    digest = hashlib.sha256(b"LanLink-Android-Release-Key-v1\n" + secret.encode("utf-8")).digest()
    priv_d = (int.from_bytes(digest, "big") % (N - 1)) + 1
    pub_x, pub_y = _scalar_mult(priv_d, (GX, GY))
    pub_uncompressed = b"\x04" + pub_x.to_bytes(32, "big") + pub_y.to_bytes(32, "big")

    key_der = _build_ec_private_key_der(priv_d, pub_uncompressed)
    cert_der = _build_x509_cert_der(priv_d, pub_uncompressed)
    cert_fp = hashlib.sha256(cert_der).hexdigest().upper()

    if args.expected_sha256 is not None:
        expected_sha = "".join(args.expected_sha256.split()).replace(":", "").lower()
        if len(expected_sha) != 64 or any(c not in "0123456789abcdef" for c in expected_sha):
            print("Error: --expected-sha256 must be a 64-character hex string (colons allowed).", file=sys.stderr)
            return 1
        if not hmac.compare_digest(cert_fp.lower(), expected_sha):
            print(
                f"Error: certificate SHA-256 mismatch! expected={expected_sha} actual={cert_fp.lower()}",
                file=sys.stderr,
            )
            return 1

    args.out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        key_pem = tmp_dir / "key.pem"
        cert_pem = tmp_dir / "cert.pem"
        key_pem.write_text(_to_pem("PRIVATE KEY", key_der), encoding="ascii")
        cert_pem.write_text(_to_pem("CERTIFICATE", cert_der), encoding="ascii")

        # Export standard PKCS#12 keystore compatible with Java/Gradle/apksigner
        # Pass password via private child env var (`env:`) so it never appears in process argv.
        child_env = os.environ.copy()
        child_env["LANLINK_P12_PASSOUT"] = password
        subprocess.check_call(
            [
                openssl_bin,
                "pkcs12",
                "-export",
                "-inkey",
                str(key_pem),
                "-in",
                str(cert_pem),
                "-name",
                args.alias,
                "-out",
                str(args.out),
                "-passout",
                "env:LANLINK_P12_PASSOUT",
            ],
            env=child_env,
        )
    os.chmod(args.out, 0o600)

    print(f"Derived deterministic Android release keystore: {args.out}")
    print(f"Certificate SHA-256: {':'.join(cert_fp[i:i+2] for i in range(0, 64, 2))}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
