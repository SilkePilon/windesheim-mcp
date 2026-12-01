# Login page fixtures

Tests replace `https://sts.windesheim.nl:443` and `__BASE__` with the mock server URI.

## Real (captured 2026-12-01, anonymised)

| File | Page |
|---|---|
| `adfs_login.html` | ADFS username/password form |
| `adfs_method_choice.html` | ADFS method choice (`form#options`: Azure MFA, SURFsecureID) |
| `adfs_mfa_number.html` | Azure MFA number matching (`#validEntropyNumber` = 79) |

## Synthetic (minimal HTML with the ids and names of the real pages)

Written from the spike notes and `.superpowers/sdd/2fa-research.md`; not captured from a live
login. Replace a synthetic file with an anonymised capture when that variant is seen live.

| File | Variant | Source |
|---|---|---|
| `adfs_mfa_code.html`, `adfs_mfa_code_error.html` | verification code, wrong code | PR #1 ids |
| `adfs_wrong_password.html` | `#errorText` after the password | spike |
| `autopost_saml.html`, `entra_wsfed.html`, `entra_code_formpost.html` | SSO auto-posts | spike |
| `bs_lelogin.html` | Brightspace JS redirect | spike |
| `entra_cmsi.html`, `entra_kmsi.html`, `entra_signin.html`, `entra_error.html` | Entra `$Config` pages | spike |
| `adfs_mfa_push_plain.html` | push without number (instructions filled by script) | research §3 B |
| `adfs_mfa_call.html` | phone call | research §3 E |
| `adfs_mfa_sms.html` | SMS code (code page with hidden fields) | research §3 C/D |
| `adfs_mfa_not_registered.html` | no 2FA method registered (`#errorMessage`) | research §3 G; marker text from the real pages' script |
| `adfs_error_other.html` | other ADFS error page | research §7 row 9 |
| `adfs_method_choice_scsa_only.html` | only SURFsecureID offered | research §4 |
| `surf_sfo_autopost.html` | hand-off to the SURFsecureID gateway | research §4 |
| `entra_tfa_push.html`, `entra_tfa_otp.html`, `entra_tfa_sms.html`, `entra_tfa_fido.html`, `entra_proofup.html` | Entra-side MFA (`ConvergedTFA`, `ConvergedProofUpRedirect`) | research §5 |
