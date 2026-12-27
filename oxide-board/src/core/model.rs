//! Everything Oxide Board keeps between launches. The JSON layout matches the
//! original Go Board's field for field, so its `goboard.json` loads unchanged.

use serde::{Deserialize, Deserializer, Serialize};

/// Go writes a nil slice as `null`; read that back as an empty list.
fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Writes whole floats without a fraction (`14`, not `14.0`), like Go.
fn go_f32<S: serde::Serializer>(v: &f32, s: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        s.serialize_i64(*v as i64)
    } else {
        // Go prints the shortest float32 form; f32's Display does the same.
        let shortest: f64 = format!("{v}").parse().unwrap_or(*v as f64);
        s.serialize_f64(shortest)
    }
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}
fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Data {
    #[serde(default)]
    pub version: i32,
    #[serde(default, deserialize_with = "nullable")]
    pub workspaces: Vec<Workspace>,
    #[serde(rename = "activeWorkspace", default, deserialize_with = "nullable")]
    pub active_workspace: String,
    #[serde(rename = "customThemes", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub custom_themes: Vec<CustomTheme>,
    #[serde(default, deserialize_with = "nullable")]
    pub settings: Settings,
}

/// A custom theme starts from a built-in palette, then tints the chrome and
/// optionally paints a soft gradient. Surface is the lane color.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomTheme {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub background: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub surface: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accent: String,
    #[serde(default)]
    pub gradient: bool,
    #[serde(rename = "gradientPoints", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub gradient_points: Vec<CustomGradientPoint>,
    #[serde(rename = "gradientOpacity", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub gradient_opacity: f32,
    #[serde(rename = "gradientGrain", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub gradient_grain: f32,
    /// "light", "dark" or "auto".
    #[serde(rename = "gradientMode", default, skip_serializing_if = "String::is_empty")]
    pub gradient_mode: String,
    /// "auto", "black" or "white".
    #[serde(rename = "textColor", default, skip_serializing_if = "String::is_empty")]
    pub text_color: String,
    /// The pre-mesh format, shared with Oxide Post.
    #[serde(rename = "gradientFrom", default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(rename = "gradientTo", default, skip_serializing_if = "String::is_empty")]
    pub to: String,
    #[serde(rename = "gradientAngle", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub angle: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomGradientPoint {
    #[serde(default)]
    pub color: String,
    #[serde(default, serialize_with = "go_f32")]
    pub x: f32,
    #[serde(default, serialize_with = "go_f32")]
    pub y: f32,
}

/// A separate set of boards with its own look. Theme and material of the
/// active workspace are mirrored into Settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "nullable")]
    pub boards: Vec<Board>,
    #[serde(rename = "activeBoard", default)]
    pub active_board: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub theme: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Board {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// A label color key.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(default, deserialize_with = "nullable")]
    pub columns: Vec<Column>,
}

/// A lane. Limit is an optional work-in-progress cap; zero means none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Column {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub limit: i32,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Rules::is_empty")]
    pub rules: Rules,
    #[serde(default, deserialize_with = "nullable")]
    pub cards: Vec<Card>,
}

/// What a lane gives each card created in it. Moving a card into the lane
/// changes nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The due date, in days after the card is created.
    #[serde(rename = "dueDays", default, skip_serializing_if = "Option::is_none")]
    pub due_days: Option<i64>,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub checklist: Vec<String>,
}

/// The furthest a rule can put a due date: ten years.
pub const MAX_DUE_DAYS: i64 = 3650;

impl Rules {
    pub fn is_empty(&self) -> bool {
        *self == Rules::default()
    }

    /// Fills in a new card.
    pub fn apply(&self, card: &mut Card, today: jiff::civil::Date) {
        card.label = self.label.clone();
        card.tags = self.tags.clone();
        if let Some(due) = self.due_days.and_then(|n| today.checked_add(jiff::Span::new().days(n.clamp(0, MAX_DUE_DAYS))).ok()) {
            card.due = fmt_date(due);
        }
        card.checklist = self.checklist.iter().map(|text| Check { id: new_id("chk"), text: text.clone(), done: false }).collect();
    }
}

/// Adds the comma-separated tags in `text`, without a leading # and without
/// repeating one that is there in any case. False when `text` holds none.
pub fn add_tags(tags: &mut Vec<String>, text: &str) -> bool {
    let mut any = false;
    for tag in text.split(',').map(|t| t.trim().trim_start_matches('#').trim()).filter(|t| !t.is_empty()) {
        any = true;
        if !tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
            tags.push(tag.to_string());
        }
    }
    any
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// YYYY-MM-DD.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub due: String,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub checklist: Vec<Check>,
    #[serde(rename = "createdAt", default, skip_serializing_if = "String::is_empty")]
    pub created_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Check {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub compact: bool,
    #[serde(rename = "fontSize", default, serialize_with = "go_f32")]
    pub font_size: f32,
    #[serde(default)]
    pub acrylic: bool,
    /// "none", "acrylic" or "mica".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
}

/// Card and board label keys, in picker order.
pub const LABEL_COLORS: [&str; 8] = ["red", "orange", "yellow", "green", "teal", "blue", "purple", "pink"];

/// Whether key is empty (no label) or a known label color.
pub fn valid_label(key: &str) -> bool {
    key.is_empty() || LABEL_COLORS.contains(&key)
}

pub fn new_id(prefix: &str) -> String {
    let b = uuid::Uuid::new_v4();
    let hex: String = b.as_bytes()[..6].iter().map(|x| format!("{x:02x}")).collect();
    format!("{prefix}_{hex}")
}

/// Today's local date as YYYY-MM-DD.
pub fn today() -> jiff::civil::Date {
    jiff::ZonedDateTime::now().date()
}

pub fn fmt_date(d: jiff::civil::Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// Parses YYYY-MM-DD strictly, like Go's time.Parse with "2006-01-02".
pub fn parse_date(s: &str) -> Option<jiff::civil::Date> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let digits = |r: std::ops::Range<usize>| -> Option<i32> {
        let part = &s[r];
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let (y, m, d) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    jiff::civil::Date::new(y as i16, m as i8, d as i8).ok()
}

impl Card {
    /// A card with a fresh ID and today's date.
    pub fn new(title: &str) -> Card {
        Card { id: new_id("card"), title: title.trim().to_string(), created_at: fmt_date(today()), ..Default::default() }
    }

    pub fn checklist_progress(&self) -> (usize, usize) {
        (self.checklist.iter().filter(|c| c.done).count(), self.checklist.len())
    }

    /// Whether the due date is before `today`.
    pub fn overdue(&self, today: jiff::civil::Date) -> bool {
        if self.due.is_empty() {
            return false;
        }
        parse_date(&self.due).is_some_and(|d| d < today)
    }

    /// Whether title, description, tags or checklist contain q,
    /// case-insensitively. "#home" finds the tag home.
    pub fn matches(&self, q: &str) -> bool {
        let q = q.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        if let Some(tag) = q.strip_prefix('#').filter(|t| !t.is_empty()) {
            if self.tags.iter().any(|t| t.to_lowercase().contains(tag)) {
                return true;
            }
        }
        self.title.to_lowercase().contains(&q)
            || self.tags.iter().any(|t| t.to_lowercase().contains(&q))
            || self.description.to_lowercase().contains(&q)
            || self.checklist.iter().any(|c| c.text.to_lowercase().contains(&q))
    }
}

impl Board {
    /// A board with the three lanes most boards start from.
    pub fn new(name: &str) -> Board {
        let lane = |n: &str| Column { id: new_id("col"), name: n.into(), ..Default::default() };
        Board {
            id: new_id("board"),
            name: name.trim().into(),
            color: String::new(),
            columns: vec![lane("To do"), lane("In progress"), lane("Done")],
        }
    }

    pub fn column(&self, id: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.id == id)
    }
    pub fn column_mut(&mut self, id: &str) -> Option<&mut Column> {
        self.columns.iter_mut().find(|c| c.id == id)
    }
    pub fn column_index(&self, id: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.id == id)
    }

    /// A card and the ID of the lane holding it.
    pub fn find(&self, card_id: &str) -> Option<(&Card, &Column)> {
        self.columns.iter().find_map(|col| col.cards.iter().find(|c| c.id == card_id).map(|c| (c, col)))
    }
    pub fn find_mut(&mut self, card_id: &str) -> Option<&mut Card> {
        self.columns.iter_mut().find_map(|col| col.cards.iter_mut().find(|c| c.id == card_id))
    }

    pub fn card_count(&self) -> usize {
        self.columns.iter().map(|c| c.cards.len()).sum()
    }

    /// Moves a card to `to_col` before the card `before_id`, or last when
    /// `before_id` is empty or not in that lane. Dropping on itself is a no-op.
    pub fn move_card(&mut self, card_id: &str, to_col: &str, before_id: &str) -> bool {
        if card_id == before_id || self.column(to_col).is_none() {
            return false;
        }
        let mut moving = None;
        for col in &mut self.columns {
            if let Some(i) = col.cards.iter().position(|c| c.id == card_id) {
                moving = Some(col.cards.remove(i));
                break;
            }
        }
        let Some(moving) = moving else { return false };
        let dst = self.column_mut(to_col).unwrap();
        let at = dst.cards.iter().position(|c| c.id == before_id).unwrap_or(dst.cards.len());
        dst.cards.insert(at, moving);
        true
    }

    /// Moves a lane before the lane `before_id`, or last when it is empty.
    pub fn move_column(&mut self, col_id: &str, before_id: &str) -> bool {
        if col_id == before_id {
            return false;
        }
        let Some(from) = self.column_index(col_id) else { return false };
        let moving = self.columns.remove(from);
        let at = self.columns.iter().position(|c| c.id == before_id).unwrap_or(self.columns.len());
        self.columns.insert(at, moving);
        true
    }

    pub fn delete_card(&mut self, card_id: &str) -> bool {
        for col in &mut self.columns {
            if let Some(i) = col.cards.iter().position(|c| c.id == card_id) {
                col.cards.remove(i);
                return true;
            }
        }
        false
    }

    pub fn delete_column(&mut self, col_id: &str) -> bool {
        match self.column_index(col_id) {
            Some(i) => {
                self.columns.remove(i);
                true
            }
            None => false,
        }
    }
}

impl Workspace {
    /// A workspace with one empty board.
    pub fn new(name: &str, theme: &str, material: &str) -> Workspace {
        let b = Board::new("Board");
        Workspace {
            id: new_id("ws"),
            name: name.trim().into(),
            active_board: b.id.clone(),
            boards: vec![b],
            theme: theme.into(),
            material: material.into(),
        }
    }

    pub fn board(&self, id: &str) -> Option<&Board> {
        self.boards.iter().find(|b| b.id == id)
    }
    pub fn board_mut(&mut self, id: &str) -> Option<&mut Board> {
        self.boards.iter_mut().find(|b| b.id == id)
    }

    /// Makes sure `active_board` names a board, falling back to the first.
    pub fn fix_current(&mut self) {
        if self.board(&self.active_board).is_none() {
            if let Some(b) = self.boards.first() {
                self.active_board = b.id.clone();
            }
        }
    }

    pub fn current(&self) -> Option<&Board> {
        self.board(&self.active_board).or(self.boards.first())
    }
    pub fn current_mut(&mut self) -> Option<&mut Board> {
        self.fix_current();
        let id = self.active_board.clone();
        self.board_mut(&id)
    }
}

impl Data {
    /// The workspace with this ID, falling back to the first one.
    pub fn workspace_index(&self, id: &str) -> Option<usize> {
        self.workspaces.iter().position(|w| w.id == id).or(if self.workspaces.is_empty() { None } else { Some(0) })
    }
    pub fn workspace(&self, id: &str) -> Option<&Workspace> {
        self.workspace_index(id).map(|i| &self.workspaces[i])
    }
    pub fn workspace_mut(&mut self, id: &str) -> Option<&mut Workspace> {
        self.workspace_index(id).map(|i| &mut self.workspaces[i])
    }
}

fn card(id: &str, title: &str, label: &str, due: &str, desc: &str, checks: Vec<Check>) -> Card {
    Card {
        id: id.into(),
        title: title.into(),
        label: label.into(),
        tags: vec![],
        due: due.into(),
        description: desc.into(),
        checklist: checks,
        created_at: "2026-11-02".into(),
    }
}

fn chk(id: &str, text: &str, done: bool) -> Check {
    Check { id: id.into(), text: text.into(), done }
}

fn col(id: &str, name: &str, limit: i32, cards: Vec<Card>) -> Column {
    Column { id: id.into(), name: name.into(), limit, cards, ..Default::default() }
}

pub fn default_data() -> Data {
    let personal = Workspace {
        id: "ws_personal".into(),
        name: "Personal".into(),
        boards: vec![
            Board {
                id: "board_home".into(),
                name: "Home projects".into(),
                color: "green".into(),
                columns: vec![
                    col("col_home_todo", "To do", 0, vec![
                        card("card_paint", "Paint the hallway", "yellow", "2026-12-20", "Pick a warm white. Two coats on the doors.",
                            vec![chk("chk1", "Buy paint", false), chk("chk2", "Tape the skirting", false)]),
                        card("card_shelf", "Hang the kitchen shelf", "", "", "", vec![]),
                        card("card_bike", "Service the bike", "blue", "", "Chain, brakes and tyre pressure.", vec![]),
                    ]),
                    col("col_home_doing", "In progress", 3, vec![
                        card("card_garden", "Plan the spring garden", "green", "2027-02-01", "Raised beds along the fence.",
                            vec![chk("chk3", "Measure the beds", true), chk("chk4", "Order seeds", false)]),
                    ]),
                    col("col_home_done", "Done", 0, vec![card("card_gutter", "Clear the gutters", "", "", "", vec![])]),
                ],
            },
            Board {
                id: "board_reading".into(),
                name: "Reading list".into(),
                color: "purple".into(),
                columns: vec![
                    col("col_read_next", "Up next", 0, vec![
                        card("card_book1", "The Pragmatic Programmer", "purple", "", "", vec![]),
                        card("card_book2", "A Philosophy of Software Design", "", "", "", vec![]),
                    ]),
                    col("col_read_now", "Reading", 0, vec![card(
                        "card_book3", "Designing Data-Intensive Applications", "teal", "", "Chapter 7: transactions.", vec![],
                    )]),
                    col("col_read_done", "Finished", 0, vec![]),
                ],
            },
        ],
        active_board: "board_home".into(),
        theme: "nocturne".into(),
        material: "none".into(),
    };
    let studio = Workspace {
        id: "ws_studio".into(),
        name: "Studio".into(),
        boards: vec![Board {
            id: "board_launch".into(),
            name: "Product launch".into(),
            color: "orange".into(),
            columns: vec![
                col("col_launch_backlog", "Backlog", 0, vec![
                    card("card_pricing", "Draft the pricing page", "orange", "2027-01-15", "", vec![]),
                    card("card_press", "Write the press kit", "", "", "", vec![]),
                ]),
                col("col_launch_doing", "In progress", 2, vec![card(
                    "card_onboard", "Onboarding emails", "blue", "2026-12-18", "Three emails over the first week.",
                    vec![chk("chk5", "Welcome", true), chk("chk6", "Tips", true), chk("chk7", "Feedback", false)],
                )]),
                col("col_launch_review", "Review", 0, vec![card("card_site", "Landing page copy", "pink", "", "", vec![])]),
                col("col_launch_done", "Done", 0, vec![card("card_domain", "Register the domain", "green", "", "", vec![])]),
            ],
        }],
        active_board: "board_launch".into(),
        theme: "nocturne".into(),
        material: "none".into(),
    };
    Data {
        version: 1,
        active_workspace: personal.id.clone(),
        workspaces: vec![personal, studio],
        custom_themes: vec![],
        settings: Settings {
            theme: "nocturne".into(),
            accent: "coral".into(),
            compact: false,
            font_size: 14.0,
            acrylic: false,
            material: "none".into(),
        },
    }
}

/// Built-in theme IDs; they mirror the palettes in the theme catalog.
pub const THEME_PRESET_IDS: [&str; 8] = ["nocturne", "daylight", "slate", "cocoa", "linen", "dusk", "tide", "bloom"];

pub fn is_preset_theme(id: &str) -> bool {
    THEME_PRESET_IDS.contains(&id)
}

pub fn custom_theme_by_id<'a>(themes: &'a [CustomTheme], id: &str) -> Option<&'a CustomTheme> {
    themes.iter().find(|t| t.id == id)
}

/// Whether id names System, a built-in theme, or an existing custom theme.
pub fn valid_theme(id: &str, customs: &[CustomTheme]) -> bool {
    id == "system" || is_preset_theme(id) || custom_theme_by_id(customs, id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(c: &Column) -> String {
        c.cards.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(",")
    }

    #[test]
    fn move_card_between_lanes() {
        let mut d = default_data();
        let b = &mut d.workspaces[0].boards[0];
        assert!(b.move_card("card_bike", "col_home_done", "card_gutter"));
        assert_eq!(ids(b.column("col_home_done").unwrap()), "card_bike,card_gutter");
        assert_eq!(ids(b.column("col_home_todo").unwrap()), "card_paint,card_shelf");
        assert!(!b.move_card("card_bike", "col_home_done", "card_bike"));
        assert!(b.move_card("card_bike", "col_home_todo", ""));
        assert_eq!(ids(b.column("col_home_todo").unwrap()), "card_paint,card_shelf,card_bike");
    }

    #[test]
    fn move_column_reorders() {
        let mut d = default_data();
        let b = &mut d.workspaces[0].boards[0];
        assert!(b.move_column("col_home_done", "col_home_todo"));
        let order: Vec<_> = b.columns.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(order, ["col_home_done", "col_home_todo", "col_home_doing"]);
        assert!(b.move_column("col_home_done", ""));
        assert_eq!(b.columns[2].id, "col_home_done");
    }

    #[test]
    fn overdue_and_matches() {
        let today = jiff::civil::date(2026, 12, 12);
        let mut c = Card::new("Fix the doorbell");
        c.due = "2026-12-11".into();
        assert!(c.overdue(today));
        c.due = "2026-12-12".into();
        assert!(!c.overdue(today));
        c.due = "next week".into();
        assert!(!c.overdue(today));
        c.checklist.push(chk("x", "Buy Batteries", false));
        assert!(c.matches("batteries"));
        assert!(c.matches("  "));
        assert!(!c.matches("garden"));
        c.tags.push("Home".into());
        assert!(c.matches("home") && c.matches("#hom"));
        assert!(!c.matches("#batteries"));
    }

    #[test]
    fn tags_are_cleaned() {
        let mut tags = vec!["Home".to_string()];
        assert!(add_tags(&mut tags, " #garden, home ,, Two words"));
        assert_eq!(tags, ["Home", "garden", "Two words"]);
        assert!(!add_tags(&mut tags, " , # "));
        assert_eq!(tags.len(), 3);
    }

    #[test]
    fn parse_date_is_strict() {
        assert!(parse_date("2026-12-12").is_some());
        assert!(parse_date("2026-2-12").is_none());
        assert!(parse_date("2026-02-30").is_none());
        assert!(parse_date("next week").is_none());
    }
}
