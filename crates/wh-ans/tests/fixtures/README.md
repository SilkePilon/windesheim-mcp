# Ans fixtures (anonymised)

Real Ans pages (`https://ans.app`, Windesheim, university 178, course 716245), fetched over plain HTTP
with GET requests only and anonymised before they were committed. Parser tests read them as they are;
client tests replace `https://ans.app` and the object store host
`https://d7e0acfd15964dc2a2412dbfcdebc202.objectstore.eu` with the mock server.

| Fixture | Source page | Fetched |
|---|---|---|
| `courses.html` | `/universities/178/courses` (current school year) | 2026-12-02 |
| `assignments.html` | `/universities/178/courses/716245/assignments` (29 assignments, one page) | 2026-12-01 |
| `my_results.turbo_stream.html` | `/my/results` (Ans answers `Accept: */*` with a turbo stream) | 2026-12-01 |
| `my_schedule.html` | `/my/schedule` (week 49) | 2026-12-01 |
| `result.html` | `/results/{id}` of a graded hand-in assignment (points per question) | 2026-12-01 |
| `result_no_review.html` | `/results/{id}` of a digital test without review ("Geen toetsinzage") | 2026-12-02 |
| `grading.html` | `/…/grading/view/{submission}?nav=result` (rubric, chosen level, no comment) | 2026-12-01 |
| `grading_comment.html` | the same kind of page with a teacher comment on the chosen level | 2026-12-02 |
| `result_files.html` | `/…/results/{id}/files` | 2026-12-01 |
| `uploads_submitted.html` | `/…/assignments/{id}/uploads` after submitting (button "Ingeleverd", result tab) | 2026-12-01 |
| `uploads_open.html` | `/…/assignments/{id}/uploads` of an open assignment without files (dropzone form, submit form) | 2026-12-01 |
| `uploads_ready.html` | **SYNTHETIC**: `uploads_open.html` plus one uploaded file and the submit button enabled | built 2026-12-02 |

`uploads_ready.html` exists because no live page with an uploaded but not yet submitted file was
available while planning (live writes were not allowed). It assumes that Ans renders the submit
button without `disabled` once a file is on the page (Ans' JavaScript only enables it after an
upload in the same page view and disables it again when the last file is removed).

## What was replaced

- The student's name (both orders, each part alone, also URL-encoded) → `Student, Test` / `Test Student`;
  the student number (with and without `s`) → `1234567` / `s1234567`.
- Ids of the student's own records → synthetic ids: result ids → `10000001`…`10000007`, submission ids →
  `20000001`…`20000005`, upload ids → `30000001` (`30000002` in the synthetic page), criteria comment id →
  `40000001`, user id (`data-user-id`) → `1000001`, subset id → `50000001`, upload folder and object
  UUIDs → `00000000-0000-4000-8000-00000000000N`.
- Uploaded file names → `werkstuk-voorbeeld.pdf` (`concept-versie.pdf` in the synthetic page).
- Teacher comment text → "Synthetische opmerking van de docent bij dit criterium."
- Points: the graded result shows 6.0 / 8.0 (75%) with questions 1a = 2 / 4 and 1b = 4 / 4; the grading
  pages show "Op niveau" (2 / 4) and "In ontwikkeling" (1 / 4) as the chosen level (the comment moved
  with the chosen level). Per-question indicator classes `question-button--correct` were dropped.
- Upload, submission and start times shifted (`1 dec, 09:14`, `1 dec, 09:15`, `13 nov, 10:35`, …).
- Tokens: `<meta name="csrf-token">` → `CSRF-META-TOKEN`; the submit (`…/ready`) form's
  `authenticity_token` → `READY-FORM-TOKEN`; every other `authenticity_token` → `FORM-TOKEN`; the object
  store form `signature` → `SIGNATURE-REDACTED`; `temp_url_sig` → `SIG-REDACTED`; Turbo
  `signed-stream-name` → `STREAM-REDACTED`.

Kept as they are: course and assignment ids and titles, rubric level names and descriptions, learning
objectives, the object store host and form fields other than `signature`, Ans' asset URLs, Dutch
labels and date formats.

Check before changing or adding a fixture: grep the fixtures for your own name (each part), student
number, e-mail address and the real ids of your results, submissions and uploads; then for tokens (must
print nothing):

```bash
grep -rnoE '(authenticity_token" value|csrf-token" content|signature" value)="[^"]{20,}' crates/wh-ans/tests/fixtures
grep -rnoE 'temp_url_sig=[0-9a-f]{8,}|signed-stream-name="[^"]{20,}' crates/wh-ans/tests/fixtures
```

The real values are never written into this repository, not even in this README or a test.
