# mijn.windesheim fixtures (anonymised)

GraphQL answers of mijn.windesheim.nl's API (`https://graph-windesheim.azurewebsites.net/api/graphql`,
headers `X-App-Version: 3.0.0`, `Origin: https://mijn.windesheim.nl`, the session's Entra token),
fetched on 2026-12-02 with **queries only** (25 POST requests carrying GraphQL queries, among them one
introspection query; no mutation, no login: the stored refresh token renewed the access token once)
through a temporary example on `SessionManager::with_session(Source::Mijn, …)`, removed afterwards
and never committed. Anonymised before they were committed. The student's role is `Student_WOS`.

| Fixture | Query | Kind |
|---|---|---|
| `me.json` | `me { profile { windesheimId … } }` | live, all values replaced |
| `schedule.json` | `schedule(fromDate, toDate, sources: All)` (4 lessons and 1 holiday of 44 entries in Dec–Jan) | live, cut |
| `schedule_synthetic.json` | `TestActivity`, `OrwEducationalActivity`, `StudentCounsellingActivity` (none in the live range) | **SYNTHETIC** (schema) |
| `study_progress.json` | `studyProgressWOS(windesheimId)` | live |
| `course_results.json` | `courseResults(windesheimId, isatCode: "30020")` (one course, no result yet) | live |
| `test_results.json` | `testResults(windesheimId, isatCode, courseId: "V.ICTBC1")` (live: `[]`) | **SYNTHETIC** (schema) |
| `latest_test_results.json` | `latestTestResults` (live: `[]`) | **SYNTHETIC** (schema) |
| `news.json` | `news(numberOfItems: 5)`, cut to 2 | live, texts replaced |
| `announcements.json` | `announcements(first: 5)` (`totalCount` 10, `hasNextPage` true), cut to 2 | live, texts replaced |
| `announcements_page2.json` | the last page (`hasNextPage` false) | **SYNTHETIC** |
| `user_messages.json` | `userMessages(windesheimId)` (live: `[]`) | **SYNTHETIC** (schema) |
| `error_authorization.json` | `testResultsOrw(first: 1)` | live |
| `error_outdated.json` | `me` without `X-App-Version` | live |
| `error_argument_null.json` | `userMessages` without `windesheimId` | live |
| `error_validation.json` | `{ nope }` | live |

Live observations kept as tests or in the plan (not as fixtures):

- A wrong bearer token answers HTTP 401 with an empty body (→ `SignedOut`, one silent renewal).
- Without `X-App-Version` the answer has no `data` and no `errors`, only `extensions.whError` "Je
  applicatie is verouderd …".
- `profile`, `courseResults`, `testResults` and `userMessages` answer `ARGUMENT_NULL` without
  `windesheimId`; `courseResults` also needs `isatCode` (from `studyProgressWOS`), `testResults` also
  `courseId` (a course result's `id`).
- `testResultsOrw` answers `AUTHORIZATION` for the role `Student_WOS` (`studyPlan` too, read probe of
  2026-12-01); `results(windesheimId)` answers `[]` (a union of OOAPI result types; not used).
- `schedule` without `sources` returned only `USER_SETTINGS` entries; `sources: All` added the
  holidays (`HOLIDAY`). Values of `ActivitySourceEnumType`: `None`, `UserSettings`, `Educational`,
  `Test`, `StudyCounselling`, `StudentJourney`, `Holiday`, `DomainWide`, `All`. Fields of one name
  and different types in the union (`lecturers`: `[String]!` and `[Lecturer!]!`) need aliases.
- Times end in `Z` and are read as UTC (lessons from 08:30 local time); `activityDate` is the day at
  `00:00:00Z`. Not compared with the website.

## What was replaced

- `windesheimId` → `s1234567`, student number → `1234567`, name → `Test Student`, e-mail →
  `test.student@windesheim.nl`.
- Teacher names in the timetable → `AB Docent`, `CD Docent`; activity ids of lessons → synthetic UUIDs
  `00000000-0000-4000-8000-0000000000NN`.
- News titles, leads and URLs, announcement titles and HTML content → synthetic Dutch text.
- `operationId` → `00000000000000000000000000000001`.

Kept as they are: course codes and names, the study's ISAT code (`30020`, the HBO-ICT programme), room
and class-group codes, dates and times, ids of news items and announcements (public), field names.

Check before changing or adding a fixture: grep for your own name (each part), student number,
`windesheimId`, e-mail address, teacher names and study ids.
