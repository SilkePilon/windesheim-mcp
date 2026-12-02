# Brightspace fixtures (anonymised)

Valence API answers of Brightspace (`https://leren.windesheim.nl`, Windesheim), fetched over plain HTTP
with GET requests only on 2026-12-02 (24 GET requests with the stored v2 session, no login, no write)
and anonymised before they were committed. Versions: `lp` 1.57, `le` 1.98 (the server supports `le`
up to 1.100 and `lp` up to 1.64). Client tests serve them from the mock server.

| Fixture | Source | Kind |
|---|---|---|
| `myenrollments.json` | `GET /d2l/api/lp/1.57/enrollments/myenrollments/` (one page, 3 org units) | live |
| `whoami.json` | `GET /d2l/api/lp/1.57/users/whoami` | **SYNTHETIC** (shape of the live answer) |
| `toc.json` | `GET /d2l/api/le/1.98/202642/content/toc`, cut to 3 of 7 modules and 14 of 239 topics | live, cut |
| `dropbox_folders.json` | `GET /d2l/api/le/1.98/202642/dropbox/folders/` (4 of 13 folders) | live |
| `mysubmissions_submitted.json` | `GET …/dropbox/folders/179670/submissions/mysubmissions/` (status 1, no feedback) | live |
| `mysubmissions_feedback.json` | `GET …/dropbox/folders/179672/submissions/mysubmissions/` (status 3, feedback file) | live |
| `mysubmissions_empty.json` | `GET …/dropbox/folders/179673/submissions/mysubmissions/` | live |
| `calendar.json` | `GET /d2l/api/le/1.98/calendar/events/myEvents/?startDateTime=…&endDateTime=…&orgUnitIdsCSV=202642` | live |
| `grades.json` | `myGradeValues` (live: HTTP 403 `Forbidden` in the only course) | **SYNTHETIC** (Valence docs) |
| `news.json` | `news/` (live: `[]` in the only course) | **SYNTHETIC** (Valence docs) |
| `xsrf_tokens.json` | `GET /d2l/lp/auth/xsrf-tokens` (keys `hitCodePrefix`, `referrerToken`) | **SYNTHETIC** values |

Live observations kept as tests (not as fixtures): `grades/values/myGradeValues/` answers HTTP 403 with
the text body `Forbidden` (`text/html`) in a course without a grades tool, while `whoami` works;
`/d2l/api/lp/1.57/outypes/` answers 403 with JSON `{"Errors":[{"Message":"Not Authorized"}]}`; a file
topic (`content/topics/{id}/file?stream=false`) answers 200 directly on Brightspace (no redirect) with
`Content-Disposition: attachment; filename*=UTF-8''…` (also for an HTML file, `text/html`); the folder
list at `le` 1.98 has `SubmissionsRule` (with an `s`; the docs say `SubmissionRule`), value 2 (KeepAll),
in every folder; `AllowableFileType` 0 and `CustomAllowableFileTypes` null in every folder.

## What was replaced

- The student's name → `Test Student`; Brightspace user id → `1000001`; `UniqueName` → `s1234567@student.windesheim.nl`.
- Submission ids → `2000001`, `2000002`; the student's submitted file ids → `3000001`, `3000002`, the
  feedback file id → `3000003`; file names → `werkstuk-voorbeeld.pdf`, `zelfevaluatie-voorbeeld.docx`,
  `feedback-voorbeeld.docx`; file sizes → synthetic; submission dates rounded.
- The class group (org unit type 4) name and code → `ICTBC1x` / `OWG_ICTBC1x`; `LastAccessed` rounded.
- Folder instructions → "Synthetische instructie bij deze opdracht."; folder attachment names and ids →
  `voorbeeld-bijlage.drawio` / `3900001`.
- Grades, news and the XSRF token are synthetic (no live data existed or it is a secret).

Kept as they are: org unit ids (course 202642, organization 6606, group 232373), course name and code,
folder ids and names, module and topic ids, titles and course file paths, calendar events (course
deadlines), Valence field names and date formats.

Check before changing or adding a fixture: grep for your own name (each part), student number, e-mail
address, Brightspace user id and the real ids of your submissions and files; the XSRF token must stay
`XSRF-REFERRER-TOKEN`.
