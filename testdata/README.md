# Test fixtures

`test_key_1.pem` / `test_key_2.pem` are **RSA test keypairs used only by the
automated tests and the local mock OAuth server**. They are committed on
purpose so neither needs a runtime key generator (which previously pulled in a
crate with an open security advisory).

These keys are **not secrets**. They sign throwaway tokens inside the test
process and in `examples/mock_hca.rs`; nothing in production ever loads them.
They must never be reused for anything real.

Each PEM's public half is published in `src/server/auth.rs` (as `N`/`E`
base64url constants) so the tests can build a matching JWKS without a bignum
dependency.

If you ever need to regenerate them:

```sh
# one key per file, PKCS#1
openssl genrsa -traditional -out test_key_1.pem 2048
# then recompute N/E (base64url, no padding) and update the constants.
```
