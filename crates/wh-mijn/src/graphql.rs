//! The GraphQL documents this crate sends, the wire shapes of their answers, and the envelope
//! check (`data`, `errors`, `extensions.whError`). Every request asks one top-level field, so any
//! error means that field could not be read.

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::error::MijnError;

/// Sent as `X-App-Version`: without it (or with an old one) the API answers only
/// `whError` "Je applicatie is verouderd" (spec §3.4).
pub const APP_VERSION: &str = "3.0.0";

pub const ME: &str = "query Me { me { profile { windesheimId displayName } } }";

/// `lecturers` is `[String]!` on lessons and tests but `[Lecturer!]!` elsewhere: GraphQL needs
/// aliases for fields of one name and different types.
pub const SCHEDULE: &str = "query Schedule($from: DateTime, $to: DateTime, $sources: ActivitySourceEnumType) { \
schedule(fromDate: $from, toDate: $to, sources: $sources) { __typename \
... on EducationalActivity { activityId startTime endTime studyActivity source room classCode comment publicationText courseCode courseName lecturerNames: lecturers } \
... on TestActivity { activityId startTime endTime studyActivity source room classCode comment publicationText courseCode courseName lecturerNames: lecturers test { testName } location { locationName locationCity } } \
... on OrwEducationalActivity { activityId startTime endTime studyActivity source room classCode comment publicationText courseCode courseName educationalActivityName lecturerRefs: lecturers { lecturerName } locations { locationName locationCity } } \
... on StudentCounsellingActivity { activityId startTime endTime studyActivity source room classCode comment courseCode courseName lecturerRefs: lecturers { lecturerName } locations { locationName locationCity } } \
... on HolidayActivity { activityId startTime endTime studyActivity source } \
... on DomainWideActivity { activityId startTime endTime studyActivity source comment groups lecturerRefs: lecturers { lecturerName } locations { locationName locationCity } } } }";

pub const STUDY_PROGRESS: &str = "query Progress($id: String) { studyProgressWOS(windesheimId: $id) { \
isatCode description ectsAchievedPropaedeutic ectsToBeAchievedPropaedeutic ectsAchieved ectsToBeAchieved } }";

pub const COURSE_RESULTS: &str = "query Courses($id: String, $isat: String) { courseResults(windesheimId: $id, isatCode: $isat) { \
id testDate score status courseName courseAbbreviation courseEcts } }";

/// `testResults` needs the study (`isatCode`) and the course (`courseId`, a course result's `id`);
/// without them it answers `ARGUMENT_NULL` (live, 2026-12-02).
pub const TEST_RESULTS: &str = "query Tests($id: String, $isat: String, $course: String) { testResults(windesheimId: $id, isatCode: $isat, courseId: $course) { \
id testDate description result status currentSituation lastModified course { abbreviation name } } }";

pub const LATEST_TEST_RESULTS: &str = "query Latest { latestTestResults { \
id testDate description result status currentSituation lastModified course { abbreviation name } } }";

pub const NEWS: &str = "query News($n: Int) { news(numberOfItems: $n) { \
id title publicationDate messageType lead url content target urgent } }";

pub const ANNOUNCEMENTS: &str = "query Announcements($first: Int, $after: String) { announcements(first: $first, after: $after) { \
pageInfo { hasNextPage endCursor } items { id messageType title content targets source lastModified urgent } } }";

pub const USER_MESSAGES: &str = "query Messages($id: String) { userMessages(windesheimId: $id) { \
userMessageId communicationSubject createdAt title message read } }";

#[derive(Deserialize)]
struct Envelope {
    data: Option<serde_json::Value>,
    #[serde(default)]
    errors: Vec<GqlError>,
    extensions: Option<Extensions>,
}

#[derive(Deserialize)]
struct GqlError {
    message: String,
    /// The field the error belongs to; a validation or syntax error (the query itself no longer
    /// fits the API) has none.
    #[serde(default)]
    path: Option<Vec<serde_json::Value>>,
    extensions: Option<ErrorExtensions>,
}

#[derive(Deserialize)]
struct ErrorExtensions {
    code: Option<String>,
}

#[derive(Deserialize)]
struct Extensions {
    #[serde(rename = "whError")]
    wh_error: Option<String>,
}

/// Whether `body` is a GraphQL answer that carries errors (whatever its HTTP status).
pub fn has_errors(body: &str) -> bool {
    serde_json::from_str::<Envelope>(body).is_ok_and(|e| !e.errors.is_empty())
}

/// The `data` of a GraphQL answer as `T`, or why not: an `AUTHORIZATION` error, another GraphQL
/// error about a field (Windesheim's own `whError` text when there is one), an outdated client,
/// or a changed answer. An error without `path` (a validation or syntax error: the query no
/// longer fits the API) is a changed answer as well.
pub fn decode<T: DeserializeOwned>(what: &'static str, body: &str) -> Result<T, MijnError> {
    let env: Envelope = serde_json::from_str(body).map_err(|e| MijnError::SiteChanged {
        what,
        detail: format!("not a GraphQL answer: {e}"),
    })?;
    let wh_error = env
        .extensions
        .and_then(|e| e.wh_error)
        .map(|w| w.trim().to_owned())
        .filter(|w| !w.is_empty());
    if let Some(first) = env.errors.first() {
        let code = first
            .extensions
            .as_ref()
            .and_then(|e| e.code.clone())
            .unwrap_or_else(|| "GRAPHQL".into());
        if code == "AUTHORIZATION" {
            return Err(MijnError::NotAuthorized { what });
        }
        if first.path.as_ref().is_none_or(Vec::is_empty) {
            // not about one field: the API refused the query document itself
            return Err(MijnError::SiteChanged {
                what,
                detail: format!(
                    "the API no longer accepts the query: {} ({code})",
                    first.message.trim()
                ),
            });
        }
        return Err(MijnError::Graphql {
            what,
            code,
            message: wh_error.unwrap_or_else(|| first.message.clone()),
        });
    }
    match env.data.filter(|d| !d.is_null()) {
        Some(data) => serde_json::from_value(data).map_err(|e| MijnError::SiteChanged {
            what,
            detail: e.to_string(),
        }),
        None => Err(match wh_error {
            Some(w) if w.to_lowercase().contains("verouderd") => MijnError::Outdated(w),
            Some(w) => MijnError::Graphql {
                what,
                code: "whError".into(),
                message: w,
            },
            None => MijnError::SiteChanged {
                what,
                detail: "no data and no error".into(),
            },
        }),
    }
}

// ---- wire shapes (camelCase, only the fields asked for) ----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeData {
    pub me: WireMe,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireMe {
    pub profile: WireProfile,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireProfile {
    pub windesheim_id: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ScheduleData {
    pub schedule: Vec<WireActivity>,
}

/// One member of the `ActivityType` union; a member type this crate does not ask for has only
/// `__typename`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireActivity {
    #[serde(rename = "__typename")]
    pub typename: String,
    pub activity_id: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub study_activity: Option<String>,
    pub source: Option<String>,
    pub room: Option<String>,
    pub class_code: Option<String>,
    pub comment: Option<String>,
    pub publication_text: Option<String>,
    pub course_code: Option<String>,
    pub course_name: Option<String>,
    pub educational_activity_name: Option<String>,
    pub lecturer_names: Option<Vec<Option<String>>>,
    pub lecturer_refs: Option<Vec<WireLecturer>>,
    pub locations: Option<Vec<WireLocation>>,
    pub location: Option<WireLocation>,
    pub test: Option<WireTest>,
    pub groups: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireLecturer {
    pub lecturer_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireLocation {
    pub location_name: String,
    pub location_city: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireTest {
    pub test_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressData {
    #[serde(rename = "studyProgressWOS")]
    pub study_progress_wos: Vec<WireStudy>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireStudy {
    pub isat_code: String,
    pub description: String,
    pub ects_achieved_propaedeutic: i64,
    pub ects_to_be_achieved_propaedeutic: i64,
    pub ects_achieved: i64,
    pub ects_to_be_achieved: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseResultsData {
    pub course_results: Vec<WireCourseResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireCourseResult {
    pub id: String,
    pub test_date: Option<String>,
    pub score: String,
    pub status: String,
    pub course_name: String,
    pub course_abbreviation: String,
    pub course_ects: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestResultsData {
    pub test_results: Vec<WireTestResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestTestResultsData {
    pub latest_test_results: Vec<WireTestResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireTestResult {
    pub id: String,
    pub test_date: Option<String>,
    pub description: String,
    pub result: String,
    pub status: String,
    pub current_situation: bool,
    pub last_modified: Option<String>,
    pub course: Option<WireTestCourse>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireTestCourse {
    pub abbreviation: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct NewsData {
    pub news: Vec<WireNews>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireNews {
    pub id: String,
    pub title: String,
    pub publication_date: String,
    pub message_type: Option<String>,
    pub lead: Option<String>,
    pub url: Option<String>,
    pub content: Option<String>,
    pub target: Option<String>,
    pub urgent: bool,
}

#[derive(Debug, Deserialize)]
pub struct AnnouncementsData {
    /// `null` when the student has none.
    pub announcements: Option<WireAnnouncements>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireAnnouncements {
    pub page_info: WirePageInfo,
    pub items: Option<Vec<Option<WireAnnouncement>>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WirePageInfo {
    pub has_next_page: bool,
    pub end_cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireAnnouncement {
    pub id: String,
    pub message_type: Option<String>,
    pub title: String,
    pub content: Option<String>,
    #[serde(default)]
    pub targets: Vec<Option<String>>,
    pub source: Option<String>,
    pub last_modified: String,
    pub urgent: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagesData {
    pub user_messages: Vec<WireMessage>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireMessage {
    pub user_message_id: Option<String>,
    pub communication_subject: Option<String>,
    pub created_at: String,
    pub title: String,
    pub message: String,
    pub read: bool,
}
