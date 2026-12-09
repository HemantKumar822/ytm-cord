//! YouTube Music pages and actions, read from the InnerTube responses music.youtube.com
//! itself gets (see `ytmapi.rs` for the transport): home feed, search, albums,
//! playlists, artists, radio, and charts.
//!
//! Adapted from `grapedjuice/ytm-rs` (GPL-3.0-only).

use serde_json::{Value, json};

pub use crate::model::artist_release_card;
use crate::model::{
    ArtistPage, ArtistReleaseLoad, ArtistReleasePage, ArtistReleaseShelf, ArtistReleaseSource,
    Card, Chip, Collection, Link, PlaylistSort, Shelf, ShelfKind, Target, Thumb, Track,
};
use crate::ytmapi::Api;

pub struct HomePage {
    pub chips: Vec<Chip>,
    pub shelves: Vec<Shelf>,
    pub continuation: Option<String>,
}

pub async fn home(api: &Api, params: Option<&str>, auth: bool) -> anyhow::Result<HomePage> {
    let mut body = json!({ "browseId": "FEmusic_home" });
    if let Some(p) = params {
        body["params"] = json!(p);
    }
    Ok(parse_home(&api.call("browse", body, auth).await?))
}

/// Whether podcasts are shown. Off by default: no Podcasts chip on Home, and shows
/// and episodes are left out wherever YouTube Music lists them.
static PODCASTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_podcasts(on: bool) {
    PODCASTS.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn podcasts() -> bool {
    PODCASTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A podcast show's page id is "MPSP" and its playlist's id.
pub fn list_id(id: &str) -> &str {
    id.strip_prefix(SHOW_PREFIX).unwrap_or(id)
}

const SHOW_PREFIX: &str = "MPSP";

fn parse_home(v: &Value) -> HomePage {
    let sec = &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"];
    let chips = arr(&sec["header"]["chipCloudRenderer"]["chips"])
        .iter()
        .map(|c| &c["chipCloudChipRenderer"])
        .filter(|c| podcasts() || !podcasts_chip(c))
        .filter_map(|c| {
            let selected = c["isSelected"].as_bool().unwrap_or(false);
            let ep = if selected {
                &c["onDeselectedCommand"]
            } else {
                &c["navigationEndpoint"]
            };
            Some(Chip {
                title: text(&c["text"])?,
                params: ep["browseEndpoint"]["params"].as_str().map(str::to_owned),
                selected,
            })
        })
        .collect();
    HomePage {
        chips,
        shelves: shelves(&sec["contents"]),
        continuation: continuation(sec),
    }
}

/// Home's Podcasts chip: by its title in English, and in any language by what it selects.
fn podcasts_chip(c: &Value) -> bool {
    let params = c["navigationEndpoint"]["browseEndpoint"]["params"]
        .as_str()
        .unwrap_or_default();
    text(&c["text"]).as_deref() == Some("Podcasts")
        || params
            .strip_prefix("ggNC")
            .is_some_and(|p| p.as_bytes().chunks(8).any(|e| e == b"SgQIDBAD"))
}

pub async fn home_more(api: &Api, token: &str, auth: bool) -> anyhow::Result<HomePage> {
    let v = api
        .call("browse", json!({ "continuation": token }), auth)
        .await?;
    let sec = &v["continuationContents"]["sectionListContinuation"];
    Ok(HomePage {
        chips: vec![],
        shelves: shelves(&sec["contents"]),
        continuation: continuation(sec),
    })
}

// --------------------------------------------------------------- moods & genres

/// A group of Explore's Moods & genres ("Moods & moments", "Genres").
pub struct MoodGroup {
    pub title: String,
    pub moods: Vec<Mood>,
}

/// One of its categories: its browse params, and the colour of its stripe (ARGB).
pub struct Mood {
    pub title: String,
    pub params: String,
    pub color: u32,
}

/// A category's page: shelves of playlists.
pub struct MoodPage {
    pub params: String,
    pub title: String,
    pub shelves: Vec<Shelf>,
}

pub async fn moods(api: &Api, auth: bool) -> anyhow::Result<Vec<MoodGroup>> {
    Ok(parse_moods(
        &api.call(
            "browse",
            json!({ "browseId": "FEmusic_moods_and_genres" }),
            auth,
        )
        .await?,
    ))
}

fn parse_moods(v: &Value) -> Vec<MoodGroup> {
    let sec = &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"];
    arr(&sec["contents"])
        .iter()
        .filter_map(|s| {
            let g = &s["gridRenderer"];
            let title = text(&g["header"]["gridHeaderRenderer"]["title"])?;
            let moods: Vec<Mood> = arr(&g["items"])
                .iter()
                .filter_map(|i| {
                    let b = &i["musicNavigationButtonRenderer"];
                    let params = b["clickCommand"]["browseEndpoint"]["params"]
                        .as_str()?
                        .to_owned();
                    Some(Mood {
                        title: text(&b["buttonText"])?,
                        params,
                        color: b["solid"]["leftStripeColor"].as_u64().unwrap_or(0) as u32,
                    })
                })
                .collect();
            (!moods.is_empty()).then_some(MoodGroup { title, moods })
        })
        .collect()
}

pub async fn mood(api: &Api, params: &str, auth: bool) -> anyhow::Result<MoodPage> {
    let v = api
        .call(
            "browse",
            json!({ "browseId": "FEmusic_moods_and_genres_category", "params": params }),
            auth,
        )
        .await?;
    Ok(parse_mood(&v, params))
}

fn parse_mood(v: &Value, params: &str) -> MoodPage {
    let sec = &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"];
    MoodPage {
        params: params.to_owned(),
        title: text(&v["header"]["musicHeaderRenderer"]["title"]).unwrap_or_default(),
        shelves: shelves(&sec["contents"]),
    }
}

// ----------------------------------------------------------------------- search

/// `search` filters, as the chips on music.youtube.com's results set them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    Songs,
    Albums,
    Artists,
    /// Playlists made by YouTube Music (not the community ones).
    Playlists,
    /// Playlists made by YouTube Music's listeners, which the site keeps on their own
    /// shelf.
    Community,
    Videos,
    /// Podcast shows.
    Podcasts,
    /// Podcast episodes.
    Episodes,
}

impl Filter {
    fn params(self) -> &'static str {
        match self {
            Filter::Songs => "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Filter::Albums => "EgWKAQIYAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Filter::Artists => "EgWKAQIgAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Filter::Playlists => "EgeKAQQoADgBahIQAxAEEAkQDhAKEAUQERAQEBU%3D",
            Filter::Community => "EgeKAQQoAEABahIQAxAEEAkQDhAKEAUQERAQEBU%3D",
            Filter::Videos => "EgWKAQIQAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Filter::Podcasts => "EgWKAQJQAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
            Filter::Episodes => "EgWKAQJIAWoQEAMQBBAJEAoQBRAREBAQFQ%3D%3D",
        }
    }
}

async fn search_as(
    api: &Api,
    query: &str,
    filter: Filter,
    auth: bool,
) -> anyhow::Result<Vec<Value>> {
    Ok(search_page_rows(
        &api.call(
            "search",
            json!({ "query": query, "params": filter.params() }),
            auth,
        )
        .await?,
    )
    .0)
}

/// One page of a filtered search: its rows and the token for the page after it.
#[derive(Clone, Debug, Default)]
pub struct SearchPage {
    pub tracks: Vec<Track>,
    pub continuation: Option<String>,
}

/// A search answer's rows and next-page token.
fn search_page_rows(v: &Value) -> (Vec<Value>, Option<String>) {
    let mut rows = Vec::new();
    let mut token = None;
    let sections = arr(
        &v["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]
            ["contents"],
    );
    if !sections.is_empty() {
        for s in sections {
            let shelf = &s["musicShelfRenderer"];
            if shelf.is_null() {
                continue;
            }
            let items = arr(&shelf["contents"]);
            rows.extend(items.iter().cloned());
            token = token
                .or_else(|| continuation(shelf))
                .or_else(|| item_token(items));
        }
        return (rows, token);
    }
    let appended = arr(
        &v["onResponseReceivedActions"][0]["appendContinuationItemsAction"]["continuationItems"],
    );
    if !appended.is_empty() {
        rows.extend(appended.iter().cloned());
        return (rows, item_token(appended));
    }
    let shelf = &v["continuationContents"]["musicShelfContinuation"];
    if !shelf.is_null() {
        let items = arr(&shelf["contents"]);
        rows.extend(items.iter().cloned());
        return (rows, continuation(shelf).or_else(|| item_token(items)));
    }
    let sec = &v["continuationContents"]["sectionListContinuation"];
    for s in arr(&sec["contents"]) {
        let shelf = &s["musicShelfRenderer"];
        let items = arr(&shelf["contents"]);
        rows.extend(items.iter().cloned());
        token = token
            .or_else(|| continuation(shelf))
            .or_else(|| item_token(items));
    }
    (rows, token.or_else(|| continuation(sec)))
}

fn search_rows(v: &Value) -> Vec<Value> {
    search_page_rows(v).0
}

fn track_page(v: &Value) -> SearchPage {
    let (rows, continuation) = search_page_rows(v);
    SearchPage {
        tracks: rows
            .iter()
            .filter_map(|i| list_item(&i["musicResponsiveListItemRenderer"]))
            .collect(),
        continuation,
    }
}

/// The songs for a search, with the token for its next page.
pub async fn search_songs_page(api: &Api, query: &str, auth: bool) -> anyhow::Result<SearchPage> {
    Ok(track_page(
        &api.call(
            "search",
            json!({ "query": query, "params": Filter::Songs.params() }),
            auth,
        )
        .await?,
    ))
}

/// The videos for a search, with the token for its next page.
pub async fn search_videos_page(api: &Api, query: &str, auth: bool) -> anyhow::Result<SearchPage> {
    Ok(track_page(
        &api.call(
            "search",
            json!({ "query": query, "params": Filter::Videos.params() }),
            auth,
        )
        .await?,
    ))
}

/// The page after `token`: the songs or videos a filtered search listed next.
pub async fn search_more(api: &Api, token: &str, auth: bool) -> anyhow::Result<SearchPage> {
    Ok(track_page(
        &api.call("search", json!({ "continuation": token }), auth)
            .await?,
    ))
}

pub async fn search_songs(api: &Api, query: &str, auth: bool) -> anyhow::Result<Vec<Track>> {
    Ok(search_songs_page(api, query, auth).await?.tracks)
}

/// Like [`search_songs`], in English whatever the configured locale says.
pub async fn search_songs_in_english(
    api: &Api,
    query: &str,
    auth: bool,
) -> anyhow::Result<Vec<Track>> {
    let v = api
        .call_in_english(
            "search",
            json!({ "query": query, "params": Filter::Songs.params() }),
            auth,
        )
        .await?;
    Ok(search_rows(&v)
        .iter()
        .filter_map(|i| list_item(&i["musicResponsiveListItemRenderer"]))
        .collect())
}

/// Videos for a search: music videos and plain uploads, which song results leave out.
pub async fn search_videos(api: &Api, query: &str, auth: bool) -> anyhow::Result<Vec<Track>> {
    Ok(search_videos_page(api, query, auth).await?.tracks)
}

/// A song's plays as YouTube Music counts them. `None` when the song isn't among the results.
pub async fn song_plays(api: &Api, t: &Track) -> anyhow::Result<Option<u64>> {
    let query = format!("{} {}", t.artist_line(), t.title);
    Ok(search_songs(api, query.trim(), false)
        .await?
        .into_iter()
        .find(|s| s.id == t.id)
        .and_then(|s| s.plays))
}

/// Podcast episodes for a search.
pub async fn search_episodes(api: &Api, query: &str, auth: bool) -> anyhow::Result<Vec<Track>> {
    Ok(search_as(api, query, Filter::Episodes, auth)
        .await?
        .iter()
        .filter_map(|i| episode_row(&i["musicResponsiveListItemRenderer"]))
        .collect())
}

pub async fn search_cards(
    api: &Api,
    query: &str,
    filter: Filter,
    auth: bool,
) -> anyhow::Result<Vec<Card>> {
    Ok(search_as(api, query, filter, auth)
        .await?
        .iter()
        .filter_map(|i| list_card(&i["musicResponsiveListItemRenderer"]))
        .collect())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub text: String,
    pub forget: Option<String>,
}

/// Search terms for `input`, and the songs, videos, artists and albums it most likely means.
pub async fn suggestions(
    api: &Api,
    input: &str,
    auth: bool,
) -> anyhow::Result<(Vec<Suggestion>, Vec<Card>)> {
    let v = api
        .call(
            "music/get_search_suggestions",
            json!({ "input": input }),
            auth,
        )
        .await?;
    Ok((parse_suggestions(&v), parse_suggested_hits(&v)))
}

fn parse_suggested_hits(v: &Value) -> Vec<Card> {
    parse_suggested_hits_with(v, podcasts())
}

fn parse_suggested_hits_with(v: &Value, show_podcasts: bool) -> Vec<Card> {
    arr(&v["contents"][1]["searchSuggestionsSectionRenderer"]["contents"])
        .iter()
        .filter_map(|i| suggested_hit(&i["musicResponsiveListItemRenderer"], show_podcasts))
        .collect()
}

fn suggested_hit(r: &Value, show_podcasts: bool) -> Option<Card> {
    if let Some(c) = list_card(r) {
        return Some(c);
    }
    let detail = &r["flexColumns"][1]["musicResponsiveListItemFlexColumnRenderer"]["text"];
    let subtitle = || {
        runs(detail)
            .filter_map(|r| r["text"].as_str())
            .collect::<String>()
    };
    if !show_links(detail).is_empty() {
        let t = episode_row(r).filter(|_| show_podcasts)?;
        return Some(Card {
            title: t.title.clone(),
            subtitle: subtitle(),
            thumbs: t.thumbs.clone(),
            round: false,
            links: t.artists.clone(),
            target: Target::Song(t),
            album: None,
        });
    }
    let mut t = list_item(r)?;
    let mut lead = runs(detail);
    if let (Some(kind), Some(dot)) = (lead.next(), lead.next())
        && kind["navigationEndpoint"].is_null()
        && dot["text"].as_str().is_some_and(|s| s.trim() == "•")
    {
        let kind = kind["text"].as_str().unwrap_or_default();
        if t.artists
            .first()
            .is_some_and(|a| a.id.is_none() && a.name == kind)
        {
            t.artists.remove(0);
        }
    }
    Some(Card {
        title: t.title.clone(),
        subtitle: subtitle(),
        thumbs: t.thumbs.clone(),
        round: false,
        links: t.artists.clone(),
        target: Target::Song(t),
        album: None,
    })
}

fn parse_suggestions(v: &Value) -> Vec<Suggestion> {
    let items = &v["contents"][0]["searchSuggestionsSectionRenderer"]["contents"];
    arr(items)
        .iter()
        .filter_map(|i| {
            let past = &i["historySuggestionRenderer"];
            let r = if past.is_null() {
                &i["searchSuggestionRenderer"]
            } else {
                past
            };
            Some(Suggestion {
                text: text(&r["suggestion"])?,
                forget: past["serviceEndpoint"]["feedbackEndpoint"]["feedbackToken"]
                    .as_str()
                    .map(str::to_owned),
            })
        })
        .collect()
}

// ------------------------------------------------------------- albums, playlists

pub async fn album(api: &Api, id: &str) -> anyhow::Result<Collection> {
    let v = api.call("browse", json!({ "browseId": id }), false).await?;
    let (mut a, videos) = parse_album(&v, id)
        .ok_or_else(|| anyhow::anyhow!("YouTube Music returned an empty album"))?;
    if !videos.is_empty() {
        let english = if api.locale().hl == crate::locale::ENGLISH.hl {
            None
        } else {
            let v = api
                .call_in_english("browse", json!({ "browseId": id }), false)
                .await;
            v.ok()
                .and_then(|v| parse_album(&v, id))
                .map(|(e, _)| e.tracks.into_iter().map(|t| t.title).collect::<Vec<_>>())
                .filter(|t| t.len() == a.tracks.len())
        };
        songs_for_videos(api.http(), &mut a, &videos, english.as_deref()).await;
    }
    Ok(a)
}

// ------------------------------------------------------------- song versions

/// The song version of a music video, by a signed-out search. Only a sure match counts.
pub async fn searched_song(api: &Api, video: &Track, clean: bool) -> anyhow::Result<Option<Track>> {
    let title = without_artist(&song_title(&video.title), video);
    let query = match video.artists.first() {
        Some(a) => format!("{title} {}", a.name),
        None => return Ok(None),
    };
    let hits = search_songs_in_english(api, &query, false).await?;
    Ok(hits
        .into_iter()
        .take(5)
        .find(|h| same_song(video, h) && !(clean && h.explicit)))
}

/// The music video of a song, by a signed-out videos search.
pub async fn searched_video(api: &Api, song: &Track) -> anyhow::Result<Option<Track>> {
    let Some(artist) = song
        .artists
        .first()
        .filter(|_| song.duration.is_some() && !song.has_video())
    else {
        return Ok(None);
    };
    let hits = search_videos(api, &format!("{} {}", song.title, artist.name), false).await?;
    Ok(sure_video(song, hits))
}

fn sure_video(song: &Track, hits: Vec<Track>) -> Option<Track> {
    hits.into_iter()
        .take(5)
        .find(|h| h.music_video && same_song(h, song))
}

fn same_song(video: &Track, hit: &Track) -> bool {
    let title = without_artist(&song_title(&video.title), video);
    let base = base_title(&title);
    let fits = match (video.duration, hit.duration) {
        (Some(v), Some(s)) => s + 30.max(v / 5) >= v && s <= v * 2,
        _ => false,
    };
    !hit.music_video
        && !base.is_empty()
        && base == base_title(&hit.title)
        && variants(&video.title) == variants(&hit.title)
        && qualifiers_agree(&title, &hit.title)
        && !video.artists.is_empty()
        && video
            .artists
            .iter()
            .all(|a| hit.artists.iter().any(|b| same_artist(a, b)))
        && fits
}

fn qualifiers_agree(a: &str, b: &str) -> bool {
    let harmless = |q: &String| {
        let w: Vec<&str> = q.split(' ').collect();
        matches!(
            w.first(),
            Some(&("feat" | "ft" | "featuring" | "with" | "from" | "avec" | "con" | "mit" | "com"))
        ) || w.iter().any(|w| w.starts_with("remaster"))
            || w.iter().all(|w| w.bytes().all(|c| c.is_ascii_digit()))
    };
    let (qa, qb) = (qualifiers(a), qualifiers(b));
    qa.iter()
        .filter(|q| !qb.contains(q))
        .chain(qb.iter().filter(|q| !qa.contains(q)))
        .all(harmless)
}

fn qualifiers(title: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut part) = (0u32, String::new());
    for c in title.chars() {
        match c {
            '(' | '[' => {
                if depth == 0 {
                    part.clear();
                }
                depth += 1;
            }
            ')' | ']' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    out.push(words(&part));
                }
            }
            _ if depth > 0 => part.push(c),
            _ => {}
        }
    }
    out
}

fn without_artist(title: &str, video: &Track) -> String {
    let Some((lead, rest)) = title.split_once(" - ") else {
        return title.to_owned();
    };
    let lead = words(lead);
    if !rest.trim().is_empty() && video.artists.iter().any(|a| words(&a.name) == lead) {
        rest.trim().to_owned()
    } else {
        title.to_owned()
    }
}

fn same_artist(a: &Link, b: &Link) -> bool {
    if a.id.is_some() && a.id == b.id {
        return true;
    }
    let name = words(&a.name);
    let lower = b.name.to_lowercase();
    let parts = [
        " | ", " & ", ", ", " x ", " feat. ", " ft. ", " and ", " with ",
    ]
    .iter()
    .fold(vec![lower.as_str()], |parts, sep| {
        parts.iter().flat_map(|p| p.split(sep)).collect()
    });
    !name.is_empty()
        && std::iter::once(lower.as_str())
            .chain(parts)
            .any(|p| words(p) == name)
}

fn song_title(title: &str) -> String {
    const VIDEO_WORDS: &[&str] = &[
        "official",
        "video",
        "music",
        "lyric",
        "lyrics",
        "lyrical",
        "audio",
        "visualizer",
        "visualiser",
        "hd",
        "4k",
        "hq",
        "mv",
        "clip",
        "videoclip",
        "officiel",
        "full",
        "song",
        "with",
    ];
    const TRAILING: &[&str] = &[
        "official music video",
        "official lyric video",
        "official video",
        "official audio",
        "official visualizer",
        "music video",
        "lyric video",
        "lyrical video",
        "video song",
        "full video",
    ];
    let mut t = title.split(" | ").next().unwrap_or(title).to_owned();
    let mut out = String::new();
    let mut rest = t.as_str();
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') {
            ')'
        } else {
            ']'
        };
        let Some(len) = rest[open..].find(close) else {
            break;
        };
        let inner = &rest[open + 1..open + len];
        out.push_str(&rest[..open]);
        if !words(inner).split(' ').all(|w| VIDEO_WORDS.contains(&w)) {
            out.push_str(&rest[open..=open + len]);
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    t = out.trim().to_owned();
    loop {
        let ends_with = |p: &&str| {
            t.len() >= p.len()
                && t.is_char_boundary(t.len() - p.len())
                && t[t.len() - p.len()..].eq_ignore_ascii_case(p)
        };
        let Some(cut) = TRAILING
            .iter()
            .find(|p| ends_with(p))
            .map(|p| t.len() - p.len())
        else {
            break;
        };
        let shorter = t[..cut]
            .trim_end_matches(|c: char| c.is_whitespace() || "-–|:\"'".contains(c))
            .to_owned();
        if shorter.is_empty() {
            break;
        }
        t = shorter;
    }
    t
}

fn base_title(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    words(&out)
}

fn variants(title: &str) -> Vec<String> {
    const VARIANTS: &[&str] = &[
        "live",
        "acoustic",
        "remix",
        "remixed",
        "cover",
        "instrumental",
        "karaoke",
        "sped",
        "slowed",
        "reverb",
        "nightcore",
        "8d",
        "demo",
        "unplugged",
        "orchestral",
        "extended",
        "version",
        "mashup",
        "rehearsal",
        "edit",
        "mix",
        "rework",
        "bootleg",
    ];
    let mut found: Vec<String> = words(title)
        .split(' ')
        .filter(|w| VARIANTS.contains(w))
        .map(str::to_owned)
        .collect();
    found.sort();
    found.dedup();
    found
}

fn words(s: &str) -> String {
    let kept: String = s
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Swap in the album's song at the same position using Android VR's album queue.
async fn songs_for_videos(
    http: &reqwest::Client,
    a: &mut Collection,
    videos: &[usize],
    english: Option<&[String]>,
) {
    let Some(list) = a.save_id.clone().filter(|l| l.starts_with("OLAK")) else {
        return;
    };
    let songs = match crate::innertube::album_queue(http, &list).await {
        Ok(q) => album_songs(&q),
        Err(e) => {
            log::debug!("album {}: Android VR song list failed: {e:#}", a.id);
            None
        }
    };
    let Some(songs) = songs.filter(|s| s.len() == a.tracks.len()) else {
        log::info!(
            "album {}: no song list that lines up with its {} rows; playing as listed",
            a.id,
            a.tracks.len()
        );
        return;
    };
    let swapped = swap_songs(a, videos, &songs, english);
    log::info!(
        "album {}: {swapped} of {} music videos swapped for the songs",
        a.id,
        videos.len()
    );
}

#[derive(Debug, PartialEq)]
struct AlbumSong {
    id: String,
    title: String,
    duration: Option<u32>,
}

fn album_songs(v: &Value) -> Option<Vec<AlbumSong>> {
    let list = &v["contents"]["singleColumnWatchNextResults"]["playlist"]["playlist"];
    if !list["title"].as_str()?.starts_with("Album") {
        return None;
    }
    arr(&list["contents"])
        .iter()
        .map(|e| {
            let r = &e["playlistPanelVideoRenderer"];
            Some(AlbumSong {
                id: r["videoId"].as_str()?.to_owned(),
                title: text(&r["title"])?,
                duration: text(&r["lengthText"]).and_then(|l| parse_duration(&l)),
            })
        })
        .collect()
}

fn swap_songs(
    a: &mut Collection,
    videos: &[usize],
    songs: &[AlbumSong],
    english: Option<&[String]>,
) -> usize {
    let mut swapped = 0;
    for &i in videos {
        let (Some(t), Some(s)) = (a.tracks.get_mut(i), songs.get(i)) else {
            continue;
        };
        let title = english.and_then(|e| e.get(i)).unwrap_or(&t.title);
        if t.id != s.id && same_title(title, &s.title) {
            (t.id, t.duration) = (s.id.clone(), s.duration.or(t.duration));
            (t.music_video, t.video) = (false, false);
            swapped += 1;
        }
    }
    swapped
}

fn same_title(a: &str, b: &str) -> bool {
    let (a, b) = (words(without_guests(a)), words(without_guests(b)));
    !a.is_empty() && a == b
}

fn without_guests(s: &str) -> &str {
    let s = s.trim_end();
    if let Some(open) = s.rfind(['(', '['])
        && s.ends_with([')', ']'])
    {
        let inner = s[open + 1..].to_lowercase();
        if ["feat", "ft."].iter().any(|p| inner.starts_with(p)) {
            return s[..open].trim_end();
        }
    }
    s
}

fn parse_album(v: &Value, id: &str) -> Option<(Collection, Vec<usize>)> {
    let two = &v["contents"]["twoColumnBrowseResultsRenderer"];
    let h = header(two)?;
    let title = text(&h["title"])?;
    let words: Vec<String> = runs(&h["subtitle"])
        .filter_map(|r| r["text"].as_str())
        .filter(|t| t.trim() != "•")
        .map(str::to_owned)
        .collect();
    let kind = words.first().cloned().unwrap_or_else(|| "Album".into());
    let year = words.iter().rev().find(|w| is_year(w)).cloned();
    let artists = links(&h["straplineTextOne"]);
    let names = artists
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let subtitle = [Some(kind), (!names.is_empty()).then_some(names), year]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" • ");
    let thumbs = thumbs(&h["thumbnail"]["musicThumbnailRenderer"]);
    let link = Link {
        name: title.clone(),
        id: Some(id.to_owned()),
    };
    let rows = arr(&two["secondaryContents"]["sectionListRenderer"]["contents"])
        .iter()
        .flat_map(|s| arr(&s["musicShelfRenderer"]["contents"]));
    let rows: Vec<(Track, bool)> = rows
        .filter_map(|i| {
            Some((
                list_item(&i["musicResponsiveListItemRenderer"])?,
                is_video(i),
            ))
        })
        .collect();
    let videos = rows
        .iter()
        .enumerate()
        .filter(|(_, (_, video))| *video)
        .map(|(i, _)| i)
        .collect();
    let tracks = rows
        .into_iter()
        .map(|(t, _)| album_song(t, &thumbs, &artists, &link))
        .collect();
    let save_id = arr(&h["buttons"]).iter().find_map(|b| {
        let play = &b["musicPlayButtonRenderer"]["playNavigationEndpoint"];
        [
            &play["watchPlaylistEndpoint"],
            &play["watchEndpoint"],
            &b["downloadButtonRenderer"]["command"]["offlinePlaylistEndpoint"],
        ]
        .iter()
        .find_map(|e| e["playlistId"].as_str())
        .map(str::to_owned)
    });
    if let Some(list) = &save_id {
        remember_album_playlist(id, list);
    }
    let a = Collection {
        id: id.to_owned(),
        is_album: true,
        save_id,
        mix: mix(h),
        title,
        subtitle,
        artists,
        description: text(&h["description"]["musicDescriptionShelfRenderer"]["description"]),
        thumbs,
        tracks,
        set_ids: Vec::new(),
        count: None,
        owned: false,
        sorts: Vec::new(),
    };
    Some((a, videos))
}

fn album_song(mut t: Track, thumbs: &[Thumb], artists: &[Link], album: &Link) -> Track {
    if t.thumbs.is_empty() {
        t.thumbs = thumbs.to_vec();
    }
    if t.artists.is_empty() {
        t.artists = artists.to_vec();
    }
    t.album.get_or_insert_with(|| album.clone());
    t
}

/// A playlist (including mixes), with up to `limit` tracks (`None`: all of them).
pub async fn playlist(
    api: &Api,
    id: &str,
    auth: bool,
    limit: Option<usize>,
) -> anyhow::Result<Collection> {
    let (mut pl, mut token, limit) = playlist_start(api, id, auth, limit).await?;
    while pl.tracks.len() < limit {
        let Some(t) = token.take() else { break };
        let (more, ids, next) = playlist_more(api, &t, auth).await?;
        if more.is_empty() {
            break;
        }
        pl.tracks.extend(more);
        pl.set_ids.extend(ids);
        token = next;
    }
    pl.tracks.truncate(limit);
    pl.set_ids.truncate(limit);
    Ok(pl)
}

#[derive(Debug)]
pub struct NoPlaylist;

impl std::fmt::Display for NoPlaylist {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("YouTube Music returned an empty playlist")
    }
}

impl std::error::Error for NoPlaylist {}

/// A playlist's first page (about 100 songs), the next page's token, and how many
/// songs to stop at: `limit` (`None`: all), or fewer when a mix's header says so.
pub async fn playlist_start(
    api: &Api,
    id: &str,
    auth: bool,
    limit: Option<usize>,
) -> anyhow::Result<(Collection, Option<String>, usize)> {
    let browse = if id.starts_with(SHOW_PREFIX) {
        id.to_owned()
    } else {
        format!("VL{id}")
    };
    let v = api
        .call("browse", json!({ "browseId": browse }), auth)
        .await?;
    let Some((mut pl, token, count)) = parse_playlist(&v, id) else {
        if v["contents"].is_null() {
            return Err(NoPlaylist.into());
        }
        anyhow::bail!("YouTube Music returned an empty playlist");
    };
    let all = if id.starts_with("RD") {
        count.map_or(500, |c| c as usize)
    } else {
        usize::MAX
    };
    let limit = limit.map_or(all, |l| l.min(all));
    pl.tracks.truncate(limit);
    pl.set_ids.truncate(limit);
    Ok((pl, token, limit))
}

/// The playlist page after `token`: its songs, their entry ids, and the next token.
pub async fn playlist_more(
    api: &Api,
    token: &str,
    auth: bool,
) -> anyhow::Result<(Vec<Track>, Vec<Option<String>>, Option<String>)> {
    let v = api
        .call("browse", json!({ "continuation": token }), auth)
        .await?;
    Ok(playlist_continuation(&v))
}

fn parse_playlist(v: &Value, id: &str) -> Option<(Collection, Option<String>, Option<u64>)> {
    let two = &v["contents"]["twoColumnBrowseResultsRenderer"];
    let h = header(two)?;
    let shelf = &two["secondaryContents"]["sectionListRenderer"]["contents"][0];
    let shelf = if shelf["musicPlaylistShelfRenderer"].is_null() {
        &shelf["musicShelfRenderer"]
    } else {
        &shelf["musicPlaylistShelfRenderer"]
    };
    let (tracks, set_ids, token) = list_page(arr(&shelf["contents"]));
    let token = token.or_else(|| continuation(shelf));
    let face = &h["facepile"]["avatarStackViewModel"];
    let owner = face["text"]["content"].as_str().map(|name| Link {
        name: name.to_owned(),
        id:
            face["rendererContext"]["commandContext"]["onTap"]["innertubeCommand"]["browseEndpoint"]
                ["browseId"]
                .as_str()
                .map(str::to_owned),
    });
    let owners: Vec<Link> = owner
        .into_iter()
        .chain(links(&h["straplineTextOne"]))
        .collect();
    let count = song_count(&h["secondSubtitle"]);
    let sub: Vec<String> = owners.first().map(|o| o.name.clone()).into_iter().collect();
    let count = count.or(Some(tracks.len() as u64));
    let thumb = &h["thumbnail"];
    let thumb = if thumb["musicThumbnailRenderer"].is_null() {
        &thumb["croppedSquareThumbnailRenderer"]
    } else {
        &thumb["musicThumbnailRenderer"]
    };
    Some((
        Collection {
            id: id.to_owned(),
            is_album: false,
            save_id: None,
            mix: mix(h),
            title: text(&h["title"])?,
            subtitle: sub.join(" • "),
            count,
            artists: owners.into_iter().filter(|o| o.id.is_some()).collect(),
            description: text(&h["description"]["musicDescriptionShelfRenderer"]["description"]),
            thumbs: thumbs(thumb),
            tracks,
            set_ids,
            owned: owned(two),
            sorts: sorts(shelf),
        },
        token,
        count,
    ))
}

fn sorts(shelf: &Value) -> Vec<PlaylistSort> {
    let menu = &shelf["header"]["musicSideAlignedItemRenderer"]["startItems"][0]["sortFilterSubMenuRenderer"]
        ["subMenuItems"];
    arr(menu)
        .iter()
        .filter_map(|item| {
            let actions = &item["serviceEndpoint"]["playlistEditEndpoint"]["actions"];
            Some(PlaylistSort {
                name: item["title"].as_str()?.to_owned(),
                on: item["selected"].as_bool() == Some(true),
                manual: actions[0]["playlistVideoOrder"] == 0,
                actions: actions.is_array().then(|| actions.clone())?,
            })
        })
        .collect()
}

fn header(two: &Value) -> Option<&Value> {
    let c = &two["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0];
    [
        &c["musicResponsiveHeaderRenderer"],
        &c["musicEditablePlaylistDetailHeaderRenderer"]["header"]["musicResponsiveHeaderRenderer"],
    ]
    .into_iter()
    .find(|h| !h.is_null())
}

fn mix(h: &Value) -> Option<String> {
    arr(&h["buttons"])
        .iter()
        .flat_map(|b| arr(&b["menuRenderer"]["items"]))
        .find_map(|i| {
            let id = i["menuNavigationItemRenderer"]["navigationEndpoint"]["watchPlaylistEndpoint"]
                ["playlistId"]
                .as_str()?;
            id.starts_with("RDAMPL").then(|| id.to_owned())
        })
}

fn owned(two: &Value) -> bool {
    !two["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0]["musicEditablePlaylistDetailHeaderRenderer"].is_null()
}

fn playlist_continuation(v: &Value) -> (Vec<Track>, Vec<Option<String>>, Option<String>) {
    let items =
        &v["onResponseReceivedActions"][0]["appendContinuationItemsAction"]["continuationItems"];
    if !items.is_null() {
        return list_page(arr(items));
    }
    let cont = &v["continuationContents"];
    let shelf = if cont["musicPlaylistShelfContinuation"].is_null() {
        &cont["musicShelfContinuation"]
    } else {
        &cont["musicPlaylistShelfContinuation"]
    };
    let (tracks, ids, token) = list_page(arr(&shelf["contents"]));
    (tracks, ids, token.or_else(|| continuation(shelf)))
}

fn list_page(items: &[Value]) -> (Vec<Track>, Vec<Option<String>>, Option<String>) {
    let (tracks, ids) = items
        .iter()
        .filter_map(|i| {
            let r = &i["musicResponsiveListItemRenderer"];
            if r.is_null() {
                return Some((episode(&i["musicMultiRowListItemRenderer"])?, None));
            }
            Some((
                list_item(r)?,
                r["playlistItemData"]["playlistSetVideoId"]
                    .as_str()
                    .map(str::to_owned),
            ))
        })
        .unzip();
    (tracks, ids, item_token(items))
}

// ----------------------------------------------------------------------- artists

pub async fn artist(api: &Api, id: &str, auth: bool) -> anyhow::Result<ArtistPage> {
    let asked = std::time::Instant::now();
    let body = json!({ "browseId": id });
    let v = api.call("browse", body, auth).await?;
    let mut page = parse_artist(&v, id)
        .ok_or_else(|| anyhow::anyhow!("YouTube Music returned an empty artist page"))?;
    page.asked = asked;
    Ok(page)
}

fn parse_artist(v: &Value, id: &str) -> Option<ArtistPage> {
    let h = ["musicImmersiveHeaderRenderer", "musicVisualHeaderRenderer"]
        .iter()
        .map(|k| &v["header"][*k])
        .find(|h| !h.is_null())?;
    let name = text(&h["title"])?;
    let sub = &h["subscriptionButton"]["subscribeButtonRenderer"];
    let subscribers = text(&sub["subscriberCountText"])
        .or_else(|| text(&sub["shortSubscriberCountText"]))
        .and_then(|t| count(&t));
    let sections = arr(
        &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]
            ["contents"],
    );
    let me = Link {
        name: name.clone(),
        id: Some(id.to_owned()),
    };
    let mut page = ArtistPage {
        id: id.to_owned(),
        banner: thumbs(&h["thumbnail"]["musicThumbnailRenderer"]),
        subscribers,
        monthly_audience: text(&h["monthlyListenerCount"]).and_then(|t| count(&t)),
        subscribed: sub["subscribed"].as_bool().unwrap_or(false),
        channel_id: sub["channelId"].as_str().map(str::to_owned),
        mix: h["startRadioButton"]["buttonRenderer"]["navigationEndpoint"]["watchEndpoint"]["playlistId"]
            .as_str()
            .map(str::to_owned),
        asked: std::time::Instant::now(),
        description: text(&h["description"]),
        top: Vec::new(),
        top_playlist: None,
        releases: Vec::new(),
        videos: Vec::new(),
        library: Vec::new(),
        playlists: Vec::new(),
        similar: Vec::new(),
        name,
    };
    for s in sections {
        let shelf = &s["musicShelfRenderer"];
        if !shelf.is_null() && page.top.is_empty() {
            page.top = arr(&shelf["contents"])
                .iter()
                .filter_map(|i| list_item(&i["musicResponsiveListItemRenderer"]))
                .collect();
            let ep = if shelf["bottomEndpoint"].is_null() {
                &shelf["title"]["runs"][0]["navigationEndpoint"]
            } else {
                &shelf["bottomEndpoint"]
            };
            page.top_playlist = ep["browseEndpoint"]["browseId"]
                .as_str()
                .map(|b| b.strip_prefix("VL").unwrap_or(b).to_owned());
            continue;
        }
        if page.description.is_none() {
            page.description = text(&s["musicDescriptionShelfRenderer"]["description"]);
        }
        let carousel = &s["musicCarouselShelfRenderer"];
        let header = &carousel["header"]["musicCarouselShelfBasicHeaderRenderer"];
        if header["title"]["runs"][0]["navigationEndpoint"]["browseEndpoint"]["browseId"]
            .as_str()
            .is_some_and(|b| b.starts_with("MPLA"))
        {
            page.library = arr(&carousel["contents"])
                .iter()
                .filter_map(|i| two_row(&i["musicTwoRowItemRenderer"]))
                .collect();
            continue;
        }
        let title = text(&header["title"]).unwrap_or_default();
        let cards = two_rows(arr(&carousel["contents"]));
        let single = title.starts_with("Single");
        let mut releases = Vec::new();
        for card in cards {
            match card.target {
                Target::Album(_) => releases.push(artist_release_card(card, &me, single)),
                Target::Playlist(_) => page.playlists.push(card),
                Target::Artist(_) => page.similar.push(card),
                Target::Song(_) => page.videos.push(card),
            }
        }
        if !releases.is_empty() {
            let source = artist_release_source(header, single);
            let existing = source.as_ref().and_then(|source| {
                page.releases
                    .iter_mut()
                    .find(|shelf| matches!(&shelf.load, ArtistReleaseLoad::Ready(existing) if existing == source))
            });
            if let Some(shelf) = existing {
                shelf.cards.extend(releases);
            } else {
                let load = source.map_or(ArtistReleaseLoad::Exhausted, ArtistReleaseLoad::Ready);
                page.releases.push(ArtistReleaseShelf {
                    title,
                    cards: releases,
                    load,
                });
            }
        }
    }
    Some(page)
}

fn artist_release_source(header: &Value, single: bool) -> Option<ArtistReleaseSource> {
    let endpoints = [
        &header["moreContentButton"]["buttonRenderer"]["navigationEndpoint"],
        &header["title"]["runs"][0]["navigationEndpoint"],
    ];
    endpoints.iter().find_map(|ep| {
        let ep = &ep["browseEndpoint"];
        Some(ArtistReleaseSource {
            browse_id: ep["browseId"].as_str()?.to_owned(),
            params: ep["params"].as_str()?.to_owned(),
            continuation: None,
            single,
        })
    })
}

pub async fn artist_releases(
    api: &Api,
    source: &ArtistReleaseSource,
    auth: bool,
) -> anyhow::Result<ArtistReleasePage> {
    let mut body = json!({ "browseId": source.browse_id, "params": source.params });
    if let Some(token) = &source.continuation {
        body["continuation"] = json!(token);
    }
    let v = api.call("browse", body, auth).await?;
    parse_artist_releases(&v, source.continuation.as_deref())
}

fn parse_artist_releases(v: &Value, current: Option<&str>) -> anyhow::Result<ArtistReleasePage> {
    let sections = arr(
        &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]
            ["contents"],
    );
    let mut pages: Vec<_> = if current.is_some() {
        grid_continuation_items(v).into_iter().collect()
    } else {
        sections
            .iter()
            .filter_map(|s| {
                let grid = &s["gridRenderer"];
                Some((grid["items"].as_array()?.as_slice(), grid_next(grid)))
            })
            .collect()
    };
    let mut cards: Vec<Card> = pages
        .iter()
        .flat_map(|(items, _)| two_rows(items))
        .collect();
    if current.is_none() && cards.is_empty() {
        for items in sections
            .iter()
            .filter_map(|s| s["musicCarouselShelfRenderer"]["contents"].as_array())
        {
            cards.extend(two_rows(items));
            pages.push((items.as_slice(), item_token(items)));
        }
    }
    let next = pages.iter_mut().find_map(|(_, next)| next.take());
    cards.retain(|c| matches!(c.target, Target::Album(_)));
    let empty = !pages.is_empty() && pages.iter().all(|(items, _)| items.is_empty());
    anyhow::ensure!(
        empty || !cards.is_empty() || next.is_some(),
        "unrecognised artist releases page"
    );
    anyhow::ensure!(
        !next
            .as_deref()
            .is_some_and(|token| token.is_empty() || Some(token) == current),
        "invalid artist releases continuation"
    );
    Ok((cards, next))
}

// ------------------------------------------------------------- radio and explore

pub async fn comments(api: &Api, video_id: &str, auth: bool) -> anyhow::Result<Option<Value>> {
    let watch = api
        .call("next", json!({ "videoId": video_id }), auth)
        .await?;
    let tabs = &watch["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]
        ["tabs"];
    let mut tabs = tabs.as_array().into_iter().flatten();
    let tab = tabs
        .clone()
        .find(|t| t["tabRenderer"]["title"] == "Comments")
        .or_else(|| tabs.find(|t| !t["tabRenderer"]["content"]["sectionListRenderer"].is_null()));
    let Some(token) = tab.and_then(|t| first_string(&t["tabRenderer"]["content"], "continuation"))
    else {
        return Ok(None);
    };
    api.call("next", json!({ "continuation": token }), auth)
        .await
        .map(Some)
}

pub async fn lyrics(api: &Api, video_id: &str) -> anyhow::Result<Option<String>> {
    let watch = api
        .call("next", json!({ "videoId": video_id }), false)
        .await?;
    let tabs = &watch["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]
        ["tabs"];
    let Some(id) = arr(tabs)
        .iter()
        .filter_map(|t| t["tabRenderer"]["endpoint"]["browseEndpoint"]["browseId"].as_str())
        .find(|id| id.starts_with("MPLY"))
    else {
        return Ok(None);
    };
    let page = api.call("browse", json!({ "browseId": id }), false).await?;
    let text: String = arr(&page["contents"]["sectionListRenderer"]["contents"])
        .iter()
        .flat_map(|s| arr(&s["musicDescriptionShelfRenderer"]["description"]["runs"]))
        .filter_map(|r| r["text"].as_str())
        .collect();
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}

fn related_browse_id(watch: &Value) -> Option<&str> {
    let tabs = arr(
        &watch["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]
            ["tabs"],
    );
    tabs.iter()
        .filter_map(|t| {
            let tr = &t["tabRenderer"];
            let id = tr["endpoint"]["browseEndpoint"]["browseId"].as_str()?;
            (id.starts_with("MPTR") || tr["title"] == "Related").then_some(id)
        })
        .next()
}

fn parse_related(page: &Value) -> Vec<Shelf> {
    shelves(&page["contents"]["sectionListRenderer"]["contents"])
}

pub async fn related(api: &Api, video_id: &str, auth: bool) -> anyhow::Result<Vec<Shelf>> {
    let watch = api
        .call("next", json!({ "videoId": video_id }), auth)
        .await?;
    let Some(id) = related_browse_id(&watch) else {
        return Ok(Vec::new());
    };
    let page = api.call("browse", json!({ "browseId": id }), auth).await?;
    Ok(parse_related(&page))
}

pub fn lyrics_names(t: &Track) -> (String, String) {
    let title = without_artist(&song_title(&t.title), t);
    (
        without_guests(&title).to_owned(),
        t.artists
            .first()
            .map(|a| a.name.clone())
            .unwrap_or_default(),
    )
}

fn song_count(subtitle: &Value) -> Option<u64> {
    let parts: Vec<&str> = runs(subtitle)
        .filter_map(|r| r["text"].as_str())
        .filter(|t| t.trim() != "•")
        .collect();
    let part = parts
        .iter()
        .find(|t| {
            ["song", "track", "episode", "video"]
                .iter()
                .any(|w| t.contains(w))
        })
        .or(parts.get(if parts.len() == 3 { 1 } else { 0 }))?;
    leading_int(&part[part.find(|c: char| c.is_ascii_digit())?..])
}

fn leading_int(s: &str) -> Option<u64> {
    let mut digits = String::new();
    let mut chars = s.trim_start().chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if digits.is_empty()
            || !matches!(c, ',' | '.' | ' ' | '\u{a0}' | '\u{202f}')
            || !chars.peek().is_some_and(char::is_ascii_digit)
        {
            break;
        }
    }
    digits.parse().ok()
}

/// A song or video by its id alone, as the queue lists it. `None`: there's no such thing.
pub async fn song(api: &Api, video_id: &str, auth: bool) -> anyhow::Result<Option<Track>> {
    let body =
        json!({"videoId": video_id, "isAudioOnly": true, "enablePersistentPlaylistPanel": true});
    let v = api.call("next", body, auth).await?;
    let panel = &v["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]
        ["tabs"][0]["tabRenderer"]["content"]["musicQueueRenderer"]["content"]["playlistPanelRenderer"];
    Ok(panel_page(panel)
        .0
        .into_iter()
        .map(|(t, _)| t)
        .find(|t| t.id == video_id))
}

/// The page a music.youtube.com address stands for: an artist's `@handle`, an album's list.
pub async fn resolve(api: &Api, url: &str) -> anyhow::Result<Option<Target>> {
    let v = api
        .call("navigation/resolve_url", json!({ "url": url }), false)
        .await?;
    Ok(v["endpoint"]["browseEndpoint"]["browseId"]
        .as_str()
        .and_then(crate::link::page))
}

fn first_string(v: &Value, key: &str) -> Option<String> {
    match v {
        Value::Object(m) => m
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| m.values().find_map(|x| first_string(x, key))),
        Value::Array(a) => a.iter().find_map(|x| first_string(x, key)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Credit {
    pub role: String,
    pub names: Vec<String>,
}

pub async fn credits(api: &Api, video_id: &str) -> anyhow::Result<Vec<Credit>> {
    match api
        .call(
            "browse",
            json!({ "browseId": format!("MPTC{video_id}") }),
            false,
        )
        .await
    {
        Err(e)
            if e.downcast_ref::<crate::ytmapi::ApiError>()
                .is_some_and(|a| a.status == 404) =>
        {
            Ok(Vec::new())
        }
        r => Ok(parse_credits(&r?)),
    }
}

fn parse_credits(v: &Value) -> Vec<Credit> {
    let Some(dialog) = find_key(v, "dismissableDialogRenderer") else {
        return Vec::new();
    };
    arr(&dialog["sections"])
        .iter()
        .filter_map(|s| {
            let s = &s["dismissableDialogContentSectionRenderer"];
            let names: Vec<String> = text(&s["subtitle"])?
                .lines()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .collect();
            (!names.is_empty()).then(|| Credit {
                role: text(&s["title"]).unwrap_or_default(),
                names,
            })
        })
        .collect()
}

/// A song's radio, or with `mix` a list's own (an album's, playlist's or artist's, from
/// its page), as YouTube Music's Start mix plays it.
pub async fn radio(
    api: &Api,
    video_id: &str,
    mix: Option<&str>,
    auth: bool,
    limit: usize,
) -> anyhow::Result<Vec<Track>> {
    let body = match mix {
        Some(mix) => {
            json!({ "playlistId": mix, "params": "wAEB", "enablePersistentPlaylistPanel": true, "isAudioOnly": true })
        }
        None => json!({
            "playlistId": format!("RDAMVM{video_id}"),
            "params": "wAEB8gECeAE%3D",
            "enablePersistentPlaylistPanel": true,
            "isAudioOnly": true,
            "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
        }),
    };
    let v = api.call("next", body, auth).await?;
    let panel = &v["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]
        ["tabs"][0]["tabRenderer"]["content"]["musicQueueRenderer"]["content"]["playlistPanelRenderer"];
    let (mut items, mut token) = panel_page(panel);
    while radio_tracks(&items).count() < limit {
        let Some(t) = token.take() else { break };
        let body = json!({ "continuation": t, "enablePersistentPlaylistPanel": true, "isAudioOnly": true });
        let v = api.call("next", body, auth).await?;
        let (more, next) = panel_page(&v["continuationContents"]["playlistPanelContinuation"]);
        if more.is_empty() {
            break;
        }
        items.extend(more);
        token = next;
    }
    Ok(radio_tracks(&items).cloned().collect())
}

fn radio_tracks(items: &[(Track, bool)]) -> impl Iterator<Item = &Track> {
    let songs = items.iter().any(|(_, video)| !video);
    items
        .iter()
        .filter(move |(_, video)| !songs || !video)
        .map(|(t, _)| t)
}

fn panel_page(panel: &Value) -> (Vec<(Track, bool)>, Option<String>) {
    let tracks = arr(&panel["contents"])
        .iter()
        .filter_map(|i| {
            let wrapped = &i["playlistPanelVideoWrapperRenderer"]["primaryRenderer"]["playlistPanelVideoRenderer"];
            let r = if wrapped.is_null() { &i["playlistPanelVideoRenderer"] } else { wrapped };
            Some((panel_item(r)?, is_video(r)))
        })
        .collect();
    let token = panel["continuations"][0]["nextRadioContinuationData"]["continuation"]
        .as_str()
        .map(str::to_owned);
    (tracks, token)
}

pub struct Charts {
    pub top: Vec<Track>,
    pub playlists: Vec<Card>,
    pub artists: Vec<String>,
}

pub async fn charts(api: &Api) -> anyhow::Result<Charts> {
    let body = json!({ "browseId": "FEmusic_charts", "params": "sgYPRkVtdXNpY19leHBsb3Jl", "formData": { "selectedValues": [api.locale().gl] } });
    Ok(parse_charts(&api.call("browse", body, false).await?))
}

fn parse_charts(v: &Value) -> Charts {
    let mut c = Charts {
        top: Vec::new(),
        playlists: Vec::new(),
        artists: Vec::new(),
    };
    let sections = &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"]["contents"];
    for s in arr(sections) {
        for i in arr(&s["musicCarouselShelfRenderer"]["contents"])
            .iter()
            .filter(|i| !is_video(i))
        {
            if let Some(card) = two_row(&i["musicTwoRowItemRenderer"]) {
                if matches!(card.target, Target::Playlist(_)) {
                    c.playlists.push(card);
                }
                continue;
            }
            let r = &i["musicResponsiveListItemRenderer"];
            if let Some(Card {
                target: Target::Artist(id),
                ..
            }) = list_card(r)
            {
                c.artists.push(id);
            } else if c.top.len() < 100
                && let Some(t) = list_item(r)
            {
                c.top.push(t);
            }
        }
    }
    c
}

pub async fn new_albums(api: &Api, auth: bool) -> anyhow::Result<Vec<Card>> {
    let v = api
        .call(
            "browse",
            json!({ "browseId": "FEmusic_new_releases_albums" }),
            auth,
        )
        .await?;
    let sections = &v["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"]["contents"];
    Ok(grid_cards(arr(sections)))
}

fn grid_cards(sections: &[Value]) -> Vec<Card> {
    sections
        .iter()
        .flat_map(|s| arr(&s["gridRenderer"]["items"]))
        .filter_map(|i| two_row(&i["musicTwoRowItemRenderer"]))
        .collect()
}

fn grid_continuation_items(v: &Value) -> Option<(&[Value], Option<String>)> {
    let items =
        &v["onResponseReceivedActions"][0]["appendContinuationItemsAction"]["continuationItems"];
    if let Some(items) = items.as_array() {
        return Some((items, item_token(items)));
    }
    let grid = &v["continuationContents"]["gridContinuation"];
    Some((grid["items"].as_array()?.as_slice(), grid_next(grid)))
}

fn grid_next(grid: &Value) -> Option<String> {
    continuation(grid).or_else(|| item_token(arr(&grid["items"])))
}

fn two_rows(items: &[Value]) -> Vec<Card> {
    items
        .iter()
        .filter_map(|i| two_row(&i["musicTwoRowItemRenderer"]))
        .collect()
}

fn item_token(items: &[Value]) -> Option<String> {
    items.iter().find_map(|i| {
        i["continuationItemRenderer"]["continuationEndpoint"]["continuationCommand"]["token"]
            .as_str()
            .map(str::to_owned)
    })
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m
            .get(key)
            .or_else(|| m.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

fn is_year(s: &str) -> bool {
    s.get(..4)
        .is_some_and(|y| y.bytes().all(|b| b.is_ascii_digit()))
        && matches!(&s[4..], "" | "年" | "년")
}

pub async fn album_playlist(api: &Api, id: &str) -> anyhow::Result<String> {
    let v = api.call("browse", json!({ "browseId": id }), false).await?;
    parse_album(&v, id)
        .and_then(|(a, _)| a.save_id)
        .ok_or_else(|| anyhow::anyhow!("YouTube Music didn't name the album's playlist"))
}

static ALBUM_PLAYLISTS: std::sync::LazyLock<
    std::sync::RwLock<std::collections::HashMap<String, String>>,
> = std::sync::LazyLock::new(Default::default);

/// The album's playlist on youtube.com, as the last card or page that showed it said.
pub fn album_playlist_id(album_id: &str) -> Option<String> {
    ALBUM_PLAYLISTS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(album_id)
        .cloned()
}

pub(crate) fn remember_album_playlist(album_id: &str, playlist_id: &str) {
    ALBUM_PLAYLISTS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(album_id.to_owned(), playlist_id.to_owned());
}

fn note_album_playlist(album_id: &str, menu: &Value) {
    let list = arr(&menu["menuRenderer"]["items"])
        .iter()
        .filter_map(|i| i["menuNavigationItemRenderer"]["navigationEndpoint"]["watchPlaylistEndpoint"]["playlistId"].as_str())
        .find(|id| id.starts_with("OLAK"));
    if let Some(list) = list {
        remember_album_playlist(album_id, list);
    }
}

// ------------------------------------------------------------------------ parsing

fn continuation(sec: &Value) -> Option<String> {
    sec["continuations"][0]["nextContinuationData"]["continuation"]
        .as_str()
        .map(str::to_owned)
}

fn shelves(contents: &Value) -> Vec<Shelf> {
    arr(contents).iter().filter_map(shelf).collect()
}

fn shelf(s: &Value) -> Option<Shelf> {
    let r = &s["musicCarouselShelfRenderer"];
    if r.is_null() {
        return None;
    }
    let h = &r["header"]["musicCarouselShelfBasicHeaderRenderer"];
    let title = text(&h["title"])?;
    let strapline = text(&h["strapline"]);
    let strap_thumb = thumbs(&h["thumbnail"]["musicThumbnailRenderer"])
        .into_iter()
        .next()
        .map(|t| t.url);
    let own = page_type(&h["thumbnail"]["musicThumbnailRenderer"]["onTap"])
        == Some("MUSIC_PAGE_TYPE_USER_CHANNEL");
    let items: Vec<&Value> = arr(&r["contents"])
        .iter()
        .filter(|i| !is_video(i))
        .collect();
    let kind = if podcasts()
        && items
            .iter()
            .any(|i| !i["musicMultiRowListItemRenderer"].is_null())
    {
        let tracks: Vec<Track> = items
            .iter()
            .filter_map(|i| episode(&i["musicMultiRowListItemRenderer"]))
            .collect();
        let rows = r["numItemsPerColumn"]
            .as_str()
            .and_then(|n| n.parse().ok())
            .unwrap_or(3);
        ShelfKind::Songs { tracks, rows }
    } else if items
        .iter()
        .any(|i| !i["musicResponsiveListItemRenderer"].is_null())
    {
        let tracks: Vec<Track> = items
            .iter()
            .filter_map(|i| list_item(&i["musicResponsiveListItemRenderer"]))
            .collect();
        let rows = r["numItemsPerColumn"]
            .as_str()
            .and_then(|n| n.parse().ok())
            .unwrap_or(4);
        ShelfKind::Songs { tracks, rows }
    } else {
        ShelfKind::Cards(
            items
                .iter()
                .filter_map(|i| two_row(&i["musicTwoRowItemRenderer"]))
                .collect(),
        )
    };
    let empty = match &kind {
        ShelfKind::Cards(c) => c.is_empty(),
        ShelfKind::Songs { tracks, .. } => tracks.is_empty(),
    };
    (!empty).then_some(Shelf {
        title,
        strapline,
        strap_thumb,
        own,
        kind,
    })
}

fn menu_album(menu: &Value) -> Option<String> {
    arr(&menu["menuRenderer"]["items"])
        .iter()
        .map(|i| &i["menuNavigationItemRenderer"])
        .filter(|i| page_type(i) == Some("MUSIC_PAGE_TYPE_ALBUM"))
        .find_map(|i| browse_id(i).filter(|id| !id.is_empty()))
}

fn two_row(r: &Value) -> Option<Card> {
    let title = text(&r["title"])?;
    let subtitle = text(&r["subtitle"]).unwrap_or_default();
    let thumbs = thumbs(&r["thumbnailRenderer"]["musicThumbnailRenderer"]);
    let nav = &r["navigationEndpoint"];
    let target = if let Some(video_id) = nav["watchEndpoint"]["videoId"].as_str() {
        Target::Song(Track {
            id: video_id.to_owned(),
            title: title.clone(),
            artists: artist_links(&r["subtitle"]),
            album: None,
            duration: None,
            thumbs: thumbs.clone(),
            track_nr: None,
            plays: None,
            music_video: music_video(&[nav]),
            video: has_video(&[nav]),
            explicit: explicit(&r["subtitleBadges"]),
            stands_for: None,
        })
    } else if let Some(playlist) = nav["watchPlaylistEndpoint"]["playlistId"].as_str() {
        Target::Playlist(playlist.to_owned())
    } else {
        target(nav)?
    };
    if let Target::Album(id) = &target {
        note_album_playlist(id, &r["menu"]);
    }
    let round = matches!(target, Target::Artist(_));
    let album = matches!(target, Target::Song(_))
        .then(|| menu_album(&r["menu"]))
        .flatten();
    Some(Card {
        title,
        subtitle,
        thumbs,
        target,
        round,
        links: artist_links(&r["subtitle"]),
        album,
    })
}

fn target(nav: &Value) -> Option<Target> {
    let id = nav["browseEndpoint"]["browseId"].as_str()?.to_owned();
    if id.starts_with(UPLOADS) {
        return match upload_kind(&id)? {
            "MUSIC_PAGE_TYPE_ALBUM" => Some(Target::Album(id)),
            _ => Some(Target::Artist(id)),
        };
    }
    Some(match page_type(nav)? {
        "MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK" => Target::Album(id),
        "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" => Target::Artist(id),
        "MUSIC_PAGE_TYPE_LIBRARY_ARTIST" => {
            Target::Artist(id.strip_prefix("MPLA").unwrap_or(&id).to_owned())
        }
        "MUSIC_PAGE_TYPE_PLAYLIST" => {
            Target::Playlist(id.strip_prefix("VL").unwrap_or(&id).to_owned())
        }
        "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE" if podcasts() => Target::Playlist(id),
        _ => return None,
    })
}

fn list_card(r: &Value) -> Option<Card> {
    let target = target(&r["navigationEndpoint"])?;
    let col = |i: usize| &r["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"];
    let title = text(col(0))?;
    let detail = col(1);
    let line: String = runs(detail).filter_map(|r| r["text"].as_str()).collect();
    let mut parts: Vec<&str> = line.split(" • ").filter(|p| !p.is_empty()).collect();
    let unlinked_first = runs(detail)
        .next()
        .is_some_and(|r| r["navigationEndpoint"].is_null());
    if matches!(target, Target::Artist(_)) && parts.len() >= 2 && unlinked_first {
        parts.remove(0);
    }
    let subtitle = match &target {
        Target::Playlist(_) => std::iter::once("Playlist")
            .chain(parts.iter().copied().filter(|p| *p != "Playlist"))
            .collect::<Vec<_>>()
            .join(" • "),
        Target::Artist(_) if parts.is_empty() => "Artist".into(),
        _ => parts.join(" • "),
    };
    let round = matches!(target, Target::Artist(_));
    Some(Card {
        title,
        subtitle,
        thumbs: thumbs(&r["thumbnail"]["musicThumbnailRenderer"]),
        target,
        round,
        links: artist_links(detail),
        album: None,
    })
}

fn episode(r: &Value) -> Option<Track> {
    let id = r["onTap"]["watchEndpoint"]["videoId"].as_str()?.to_owned();
    let length = runs(&r["playbackProgress"]["musicPlaybackProgressRenderer"]["durationText"])
        .filter_map(|run| run["text"].as_str())
        .find_map(spoken_duration);
    Some(Track {
        id,
        title: text(&r["title"])?,
        artists: show_links(&r["secondTitle"]),
        duration: length,
        thumbs: thumbs(&r["thumbnail"]["musicThumbnailRenderer"]),
        ..Default::default()
    })
}

fn episode_row(r: &Value) -> Option<Track> {
    let mut t = list_item(r)?;
    t.artists =
        show_links(&r["flexColumns"][1]["musicResponsiveListItemFlexColumnRenderer"]["text"]);
    t.album = None;
    t.plays = None;
    Some(t)
}

fn show_links(v: &Value) -> Vec<Link> {
    runs(v)
        .filter(|run| page_type(run) == Some("MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE"))
        .map(|run| Link {
            name: run["text"].as_str().unwrap_or_default().to_owned(),
            id: browse_id(run),
        })
        .collect()
}

fn spoken_duration(s: &str) -> Option<u32> {
    let mut words = s.split_whitespace();
    let (mut total, mut any) = (0u32, false);
    while let (Some(n), Some(unit)) = (words.next(), words.next()) {
        let n: u32 = n.parse().ok()?;
        total += n * match unit.trim_end_matches('.') {
            "hr" | "hrs" | "hour" | "hours" | "h" | "Std" | "時間" | "시간" | "ч" => 3600,
            "min" | "mins" | "Min" | "分" | "분" | "мин" => 60,
            "sec" | "secs" | "s" | "Sek" | "秒" | "초" | "сек" => 1,
            _ => return None,
        };
        any = true;
    }
    any.then_some(total)
}

fn is_video(item: &Value) -> bool {
    let (two, row) = (
        &item["musicTwoRowItemRenderer"],
        &item["musicResponsiveListItemRenderer"],
    );
    let own = [
        &two["navigationEndpoint"],
        &row["overlay"],
        &row["flexColumns"][0],
        &item["navigationEndpoint"],
    ];
    has_video(&own)
}

fn has_video(parts: &[&Value]) -> bool {
    matches!(
        video_type(parts),
        Some(
            "MUSIC_VIDEO_TYPE_OMV"
                | "MUSIC_VIDEO_TYPE_UGC"
                | "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC"
        )
    )
}

fn video_type<'a>(parts: &[&'a Value]) -> Option<&'a str> {
    fn find(v: &Value) -> Option<&str> {
        match v {
            Value::Object(m) => m
                .get("musicVideoType")
                .and_then(Value::as_str)
                .or_else(|| m.values().find_map(find)),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    parts.iter().find_map(|p| find(p))
}

fn music_video(parts: &[&Value]) -> bool {
    video_type(parts) == Some("MUSIC_VIDEO_TYPE_OMV")
}

fn explicit(badges: &Value) -> bool {
    arr(badges)
        .iter()
        .any(|b| b["musicInlineBadgeRenderer"]["icon"]["iconType"] == "MUSIC_EXPLICIT_BADGE")
}

fn list_item(r: &Value) -> Option<Track> {
    let cols = arr(&r["flexColumns"]);
    let col = |i: usize| {
        cols.get(i)
            .map(|c| &c["musicResponsiveListItemFlexColumnRenderer"]["text"])
    };
    let title = text(col(0)?)?;
    let id = r["playlistItemData"]["videoId"]
        .as_str()
        .or_else(|| {
            runs(col(0)?)
                .find_map(|run| run["navigationEndpoint"]["watchEndpoint"]["videoId"].as_str())
        })?
        .to_owned();
    let mut artists = Vec::new();
    let mut album = None;
    let mut duration = None;
    let mut plays = None;
    let mut in_artists = true;
    let parts = [&r["overlay"], &r["flexColumns"][0]];
    let (music_video, video) = (music_video(&parts), has_video(&parts));
    for c in 1..cols.len() {
        let column = arr(&col(c)?["runs"]);
        for (i, run) in column.iter().enumerate() {
            let name = run["text"].as_str().unwrap_or_default();
            let (kind, id) = (upload_page(run).or_else(|| page_type(run)), browse_id(run));
            if c == 1 && in_artists {
                match name.trim() {
                    "•" => in_artists = false,
                    _ if joins_names(column, i) => {}
                    "Song" | "Video" | "Episode" if i == 0 => {}
                    n if kind.is_none_or(|k| {
                        k == "MUSIC_PAGE_TYPE_ARTIST" || k == "MUSIC_PAGE_TYPE_USER_CHANNEL"
                    }) && !looks_like_duration(n)
                        && !n.ends_with(" plays") =>
                    {
                        artists.push(Link {
                            name: n.to_owned(),
                            id: id.clone(),
                        })
                    }
                    _ => {}
                }
                if in_artists {
                    continue;
                }
            }
            match kind {
                Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL") => {
                    if let Some(known) = artists
                        .iter_mut()
                        .find(|artist| artist.name == name && artist.id.is_none())
                    {
                        known.id = id;
                    } else if !artists
                        .iter()
                        .any(|artist| artist.name == name && artist.id == id)
                    {
                        artists.push(Link {
                            name: name.to_owned(),
                            id,
                        });
                    }
                }
                Some("MUSIC_PAGE_TYPE_ALBUM") => {
                    album = Some(Link {
                        name: name.to_owned(),
                        id,
                    })
                }
                _ if duration.is_none() && looks_like_duration(name) => {
                    duration = parse_duration(name)
                }
                _ if name.ends_with(" plays") => plays = count(name),
                None if plays.is_none() && id.is_none() && (c >= 2 || !video) => {
                    plays = lone_count(name)
                }
                _ => {}
            }
        }
        in_artists = false;
    }
    if let Some(d) = r["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"]["runs"][0]["text"]
        .as_str()
        .and_then(parse_duration)
    {
        duration = Some(d);
    }
    let track_nr = text(&r["index"]).and_then(|n| n.parse().ok());
    let stands_for = like_target(&r["menu"]).filter(|v| *v != id);
    Some(Track {
        id,
        title,
        artists,
        album,
        duration,
        thumbs: thumbs(&r["thumbnail"]["musicThumbnailRenderer"]),
        track_nr,
        plays,
        music_video,
        video,
        explicit: explicit(&r["badges"]),
        stands_for,
    })
}

fn like_target(menu: &Value) -> Option<String> {
    fn find(v: &Value) -> Option<&str> {
        match v {
            Value::Object(m) => m
                .get("likeEndpoint")
                .and_then(|e| e["target"]["videoId"].as_str())
                .or_else(|| m.values().find_map(find)),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    find(menu).map(str::to_owned)
}

fn panel_item(r: &Value) -> Option<Track> {
    let id = r["videoId"].as_str()?.to_owned();
    let title = text(&r["title"])?;
    let byline = &r["longBylineText"];
    let mut artists = artist_links(byline);
    if artists.is_empty()
        && let Some(name) = runs(byline).next().and_then(|r| r["text"].as_str())
    {
        artists.push(Link {
            name: name.to_owned(),
            id: None,
        });
    }
    let album = runs(byline)
        .find(|run| page_type(run) == Some("MUSIC_PAGE_TYPE_ALBUM"))
        .map(|run| Link {
            name: run["text"].as_str().unwrap_or_default().to_owned(),
            id: browse_id(run),
        });
    Some(Track {
        id,
        title,
        artists,
        album,
        duration: text(&r["lengthText"]).as_deref().and_then(parse_duration),
        thumbs: thumbs(r),
        track_nr: None,
        plays: None,
        music_video: music_video(&[&r["navigationEndpoint"]]),
        video: has_video(&[&r["navigationEndpoint"]]),
        explicit: explicit(&r["badges"]),
        stands_for: None,
    })
}

fn artist_links(v: &Value) -> Vec<Link> {
    runs(v)
        .filter(|run| {
            matches!(
                upload_page(run).or_else(|| page_type(run)),
                Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL")
            )
        })
        .map(|run| Link {
            name: run["text"].as_str().unwrap_or_default().to_owned(),
            id: browse_id(run),
        })
        .collect()
}

fn links(v: &Value) -> Vec<Link> {
    let all = arr(&v["runs"]);
    (0..all.len())
        .filter(|&i| !joins_names(all, i))
        .filter_map(|i| {
            Some(Link {
                name: all[i]["text"].as_str()?.trim().to_owned(),
                id: browse_id(&all[i]),
            })
        })
        .collect()
}

fn joins_names(all: &[Value], i: usize) -> bool {
    let linked = |j: usize| {
        all.get(j)
            .is_some_and(|r| !r["navigationEndpoint"].is_null())
    };
    let text = all[i]["text"].as_str().unwrap_or_default();
    !linked(i)
        && (!text.chars().any(char::is_alphanumeric) || i > 0 && linked(i - 1) && linked(i + 1))
}

fn looks_like_duration(s: &str) -> bool {
    s.contains(':')
        && s.split(':')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_duration(s: &str) -> Option<u32> {
    s.split(':').try_fold(0u32, |acc, p| {
        Some(acc * 60 + p.trim().parse::<u32>().ok()?)
    })
}

fn count(s: &str) -> Option<u64> {
    count_and_rest(s).map(|(n, _)| n)
}

fn lone_count(s: &str) -> Option<u64> {
    count_and_rest(s)
        .filter(|(_, rest)| !rest.contains(|c: char| c.is_ascii_digit()))
        .map(|(n, _)| n)
}

fn count_and_rest(s: &str) -> Option<(u64, &str)> {
    let s = &s[s.find(|c: char| c.is_ascii_digit())?..];
    let b = s.as_bytes();
    let (mut num, mut fraction, mut i) = (String::new(), false, 0);
    while let Some(&c) = b.get(i) {
        let digits_after = b[i + 1..].iter().take_while(|d| d.is_ascii_digit()).count();
        match c {
            b'0'..=b'9' => num.push(c as char),
            b',' | b'.' if !fraction && digits_after == 3 => {}
            b',' | b'.' if !fraction && digits_after > 0 => {
                fraction = true;
                num.push('.');
            }
            _ => break,
        }
        i += 1;
    }
    let unit = s[i..].trim_start_matches([' ', '\u{a0}', '\u{202f}']);
    let mut words = unit
        .split(|c: char| c.is_whitespace() || c == '.')
        .filter(|w| !w.is_empty());
    let word = words.next().unwrap_or_default();
    let mult = match unit.chars().next() {
        Some('万' | '萬' | '만') => 1e4,
        Some('億' | '亿' | '억') => 1e8,
        _ => match word {
            "mil" if words.next() == Some("M") => 1e9,
            "M" if matches!(
                words.next(),
                Some("pemutaran" | "ditonton" | "kali" | "x" | "pendengar" | "subscriber")
            ) =>
            {
                1e9
            }
            "K" | "k" | "Tsd" | "mil" | "mila" | "tys" | "тыс" | "rb" | "Rb" => 1e3,
            "M" | "Mio" | "mi" | "Mln" | "mln" | "млн" | "jt" | "Jt" => 1e6,
            "B" | "Mrd" | "Md" | "bi" | "Mld" | "mld" | "млрд" | "mlr" | "Mlr" => 1e9,
            _ if fraction => return None,
            _ => 1.0,
        },
    };
    Some(((num.parse::<f64>().ok()? * mult).round() as u64, &s[i..]))
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn runs(v: &Value) -> impl Iterator<Item = &Value> {
    arr(&v["runs"]).iter()
}

fn text(v: &Value) -> Option<String> {
    let s: String = runs(v).filter_map(|r| r["text"].as_str()).collect();
    (!s.is_empty()).then_some(s)
}

fn thumbs(r: &Value) -> Vec<Thumb> {
    arr(&r["thumbnail"]["thumbnails"])
        .iter()
        .filter_map(|t| {
            Some(Thumb {
                url: t["url"].as_str()?.to_owned(),
                width: t["width"].as_u64().unwrap_or(0) as u32,
                height: t["height"].as_u64().unwrap_or(0) as u32,
            })
        })
        .collect()
}

fn page_type(v: &Value) -> Option<&str> {
    let nav = if v["navigationEndpoint"].is_null() {
        v
    } else {
        &v["navigationEndpoint"]
    };
    nav["browseEndpoint"]["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"].as_str()
}

fn browse_id(run: &Value) -> Option<String> {
    run["navigationEndpoint"]["browseEndpoint"]["browseId"]
        .as_str()
        .map(str::to_owned)
}

const UPLOADS: &str = "FEmusic_library_privately_owned_";

fn upload_kind(id: &str) -> Option<&'static str> {
    let rest = id.strip_prefix(UPLOADS)?;
    if rest.starts_with("artist_detail") {
        Some("MUSIC_PAGE_TYPE_ARTIST")
    } else if rest.starts_with("release_detail") {
        Some("MUSIC_PAGE_TYPE_ALBUM")
    } else {
        None
    }
}

fn upload_page(run: &Value) -> Option<&'static str> {
    upload_kind(run["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_playlist_sorts_come_from_the_menu() {
        let item = |title: &str, on: bool, action: Value| json!({"title": title, "selected": on, "serviceEndpoint": {"playlistEditEndpoint": {"playlistId": "PL1", "actions": [action]}}});
        let shelf = json!({"header": {"musicSideAlignedItemRenderer": {"startItems": [{"sortFilterSubMenuRenderer": {"subMenuItems": [
            item("Manual ordering", false, json!({"action": "ACTION_SET_PLAYLIST_VIDEO_ORDER", "playlistVideoOrder": 0})),
            item("Newest first", true, json!({"action": "ACTION_SET_PLAYLIST_VIDEO_ORDER", "playlistVideoOrder": 1})),
            item("Title", false, json!({"action": "ACTION_SET_PLAYLIST_DYNAMIC_SORT_PREFERENCE", "playlistDynamicSortPreference": 1})),
        ]}}]}}});
        let s = sorts(&shelf);
        let got: Vec<(&str, bool, bool)> = s
            .iter()
            .map(|s| (s.name.as_str(), s.on, s.manual))
            .collect();
        assert_eq!(
            got,
            [
                ("Manual ordering", false, true),
                ("Newest first", true, false),
                ("Title", false, false)
            ]
        );
        assert_eq!(s[1].actions[0]["playlistVideoOrder"], 1);
        let liked = json!({"header": {"musicSideAlignedItemRenderer": {"startItems": [{"sortFilterSubMenuRenderer": {"subMenuItems": [{"title": "Newest first", "selected": true}]}}]}}});
        assert!(sorts(&liked).is_empty());
    }

    #[test]
    fn moods_and_genres_are_read_with_their_categories() {
        let button = |name: &str, params: &str| {
            json!({"musicNavigationButtonRenderer": {"buttonText": {"runs": [{"text": name}]}, "solid": {"leftStripeColor": 4288988671u64},
                "clickCommand": {"browseEndpoint": {"browseId": "FEmusic_moods_and_genres_category", "params": params}}}})
        };
        let grid = |title: &str, items: Vec<Value>| json!({"gridRenderer": {"header": {"gridHeaderRenderer": {"title": {"runs": [{"text": title}]}}}, "items": items}});
        let v = json!({"contents": {"singleColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [
            grid("Moods & moments", vec![button("Chill", "p1"), button("Focus", "p2")]),
            grid("Genres", vec![button("Rock", "p3")]),
            grid("Empty", vec![]),
        ]}}}}]}}});
        let groups = super::parse_moods(&v);
        assert_eq!(
            groups.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
            ["Moods & moments", "Genres"]
        );
        assert_eq!(
            (
                groups[0].moods[1].title.as_str(),
                groups[0].moods[1].params.as_str(),
                groups[0].moods[1].color
            ),
            ("Focus", "p2", 0xFFA4_C5FF)
        );
        let page = json!({"header": {"musicHeaderRenderer": {"title": {"runs": [{"text": "Chill"}]}}},
        "contents": {"singleColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [
            {"musicCarouselShelfRenderer": {"header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"runs": [{"text": "Coffee shop blends"}]}}},
                "contents": [{"musicTwoRowItemRenderer": {"title": {"runs": [{"text": "Mellow"}]}, "navigationEndpoint": {"browseEndpoint": {"browseId": "VLRDCLAK5uy_x", "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_PLAYLIST"}}}}}}]}}
        ]}}}}]}}});
        let m = super::parse_mood(&page, "p1");
        assert_eq!(
            (
                m.title.as_str(),
                m.shelves.len(),
                m.shelves[0].title.as_str()
            ),
            ("Chill", 1, "Coffee shop blends")
        );
    }

    #[test]
    fn past_searches_come_with_their_remove_token() {
        let v = json!({"contents": [
            {"searchSuggestionsSectionRenderer": {"contents": [
                {"historySuggestionRenderer": {"suggestion": {"runs": [{"text": "lo", "bold": true}, {"text": "fi beats"}]},
                    "serviceEndpoint": {"feedbackEndpoint": {"feedbackToken": "tok"}},
                    "navigationEndpoint": {"searchEndpoint": {"query": "lofi beats"}}}},
                {"searchSuggestionRenderer": {"suggestion": {"runs": [{"text": "lo"}, {"text": "ve songs"}]}}}
            ]}},
            {"searchSuggestionsSectionRenderer": {"contents": [{"musicResponsiveListItemRenderer": {}}]}}
        ]});
        assert_eq!(
            parse_suggestions(&v),
            [
                Suggestion {
                    text: "lofi beats".into(),
                    forget: Some("tok".into())
                },
                Suggestion {
                    text: "love songs".into(),
                    forget: None
                },
            ]
        );
    }

    #[test]
    fn suggested_hits_respect_podcasts_flag() {
        let show_run = json!({"text": "Radiolab", "navigationEndpoint": {"browseEndpoint": {"browseId": "MPSPPL1",
            "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE"}}}}});
        let episode = json!({"musicResponsiveListItemRenderer": {
            "playlistItemData": {"videoId": "xjZ31IKfu4Q"},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Episode 1"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Episode"}, {"text": " • "}, show_run]}}}
            ]
        }});
        let song = json!({"musicResponsiveListItemRenderer": {
            "playlistItemData": {"videoId": "JhulBGMA7G4"},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Harder, Better, Faster, Stronger"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Song"}, {"text": " • "}, {"text": "Daft Punk"}, {"text": " • "}, {"text": "401M plays"}]}}}
            ]
        }});
        let v = json!({"contents": [{}, {"searchSuggestionsSectionRenderer": {"contents": [episode, song]}}]});
        let off = parse_suggested_hits_with(&v, false);
        assert_eq!(
            off.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(),
            ["Harder, Better, Faster, Stronger"]
        );
        let on = parse_suggested_hits_with(&v, true);
        assert_eq!(on.len(), 2);
        let Target::Song(t) = &on[0].target else {
            panic!("an episode plays")
        };
        assert_eq!(
            (t.id.as_str(), t.artist_line().as_str()),
            ("xjZ31IKfu4Q", "Radiolab")
        );
    }

    #[test]
    fn a_playlist_just_created_has_no_contents_until_its_page_has_a_header() {
        let fresh = json!({"microformat": {"microformatDataRenderer": {"noindex": true}}});
        assert!(parse_playlist(&fresh, "PLx").is_none() && fresh["contents"].is_null());
        let listed = json!({"contents": {"twoColumnBrowseResultsRenderer": {
            "tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicResponsiveHeaderRenderer": {
                "title": {"runs": [{"text": "New playlist"}]}
            }}]}}}}]
        }}});
        let (p, token, _) = parse_playlist(&listed, "PLx").unwrap();
        assert!(p.tracks.is_empty() && token.is_none());
    }

    const SEARCH_ROW: &str = r#"{"musicResponsiveListItemRenderer":{"thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"https://yt3.googleusercontent.com/JzRduI","width":60,"height":60}]}}},"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Blinding Lights","navigationEndpoint":{"watchEndpoint":{"videoId":"_l3v7ZyJZUI"}}}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Emily Dawn","navigationEndpoint":{"browseEndpoint":{"browseId":"UCpTBon3nXs5Y4OuFVr2q6Ug","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}},{"text":", "},{"text":"Vive","navigationEndpoint":{"browseEndpoint":{"browseId":"UCZOyQvwe70uoAMFSoUyWJWw","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}},{"text":" & "},{"text":"Sandy Beach","navigationEndpoint":{"browseEndpoint":{"browseId":"UCgWx_rcbegYfQuvrkwqKdEw","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}},{"text":" • "},{"text":"Blinding Lights","navigationEndpoint":{"browseEndpoint":{"browseId":"MPREb_91LK9pVGLhy","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ALBUM"}}}}},{"text":" • "},{"text":"2:52"}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"2.8K plays"}]}}}],"playlistItemData":{"videoId":"_l3v7ZyJZUI"}}}"#;
    const PLAYLIST_ROW: &str = r#"{"musicResponsiveListItemRenderer":{"thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"https://yt3.googleusercontent.com/Xl4q7A","width":60,"height":60}]}}},"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Universe...","navigationEndpoint":{"watchEndpoint":{"videoId":"F9apex1lPEw","playlistId":"RDCLAK5uy_mPolD_J22gS1SKxufARWcTZd1UrAH_0ZI"}}}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"R3HAB","navigationEndpoint":{"browseEndpoint":{"browseId":"UCjpBcfMn2g8afa3XIZmS3mw","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}},{"text":" & "},{"text":"Jason Stephenson"}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"259K plays"}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Dream inside a dream…","navigationEndpoint":{"browseEndpoint":{"browseId":"MPREb_t6uDCi8Ljsr","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ALBUM"}}}}}]}}}],"fixedColumns":[{"musicResponsiveListItemFixedColumnRenderer":{"text":{"runs":[{"text":"1:52"}]}}}],"playlistItemData":{"videoId":"F9apex1lPEw"}}}"#;
    const ALBUM_ROW: &str = r#"{"musicResponsiveListItemRenderer":{"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Alone Again","navigationEndpoint":{"watchEndpoint":{"videoId":"JH398xAYpZA","playlistId":"OLAK5uy_l4UqNJCpAF3kNaV37LHdRc_A07MmVdiSU"}}}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"54M plays"}]}}}],"fixedColumns":[{"musicResponsiveListItemFixedColumnRenderer":{"text":{"runs":[{"text":"4:11"}]}}}],"playlistItemData":{"videoId":"JH398xAYpZA"},"index":{"runs":[{"text":"1"}]}}}"#;
    const QUICK_PICK: &str = r#"{"musicResponsiveListItemRenderer":{"thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"https://yt3.googleusercontent.com/r6AM19","width":60,"height":60}]}}},"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"地味な色 - Sober Color","navigationEndpoint":{"watchEndpoint":{"videoId":"ccOWvt_7Xig","playlistId":"RDAMVMccOWvt_7Xig"}}}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"mei ehara","navigationEndpoint":{"browseEndpoint":{"browseId":"UC6E1po8d95GkLmZD2azY9Ig","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}},{"text":" • "},{"text":"37K plays"}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Sway","navigationEndpoint":{"browseEndpoint":{"browseId":"MPREb_ZVsoTQ0vbS4","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ALBUM"}}}}}]}}}],"playlistItemData":{"videoId":"ccOWvt_7Xig"}}}"#;
    const PANEL_ITEM: &str = r#"{"playlistPanelVideoRenderer":{"title":{"runs":[{"text":"Resonance"}]},"longBylineText":{"runs":[{"text":"Home","navigationEndpoint":{"browseEndpoint":{"browseId":"UCfWnoT0YX8RfjFaXmg2Eq5g","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}},{"text":" • "},{"text":"Odyssey","navigationEndpoint":{"browseEndpoint":{"browseId":"MPREb_83fMW9gQPxu","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ALBUM"}}}}},{"text":" • "},{"text":"2014"}]},"thumbnail":{"thumbnails":[{"url":"https://yt3.googleusercontent.com/S6e6T4","width":60,"height":60}]},"lengthText":{"runs":[{"text":"3:33"}]},"navigationEndpoint":{"watchEndpoint":{"videoId":"aBhrEv5Z7uc","playlistId":"RDAMVMJ7p4bzqLvCw","index":3}},"videoId":"aBhrEv5Z7uc"}}"#;
    const ARTIST_ROW: &str = r#"{"musicResponsiveListItemRenderer":{"thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"https://lh3.googleusercontent.com/U-SAmN","width":60,"height":60}]}}},"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"The Weeknd"}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Artist"},{"text":" • "},{"text":"239M monthly audience"}]}}}],"navigationEndpoint":{"browseEndpoint":{"browseId":"UClYV6hHlupm_S_ObS1W-DYw","browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}}}"#;

    fn row(s: &str) -> Value {
        serde_json::from_str::<Value>(s).unwrap()["musicResponsiveListItemRenderer"].clone()
    }

    fn names(t: &Track) -> Vec<&str> {
        t.artists.iter().map(|a| a.name.as_str()).collect()
    }

    #[test]
    fn search_row_has_artists_album_length_and_plays() {
        let t = list_item(&row(SEARCH_ROW)).unwrap();
        assert_eq!(names(&t), ["Emily Dawn", "Vive", "Sandy Beach"]);
        assert!(t.artists.iter().all(|a| a.id.is_some()));
        assert_eq!(
            t.album.as_ref().map(|a| a.name.as_str()),
            Some("Blinding Lights")
        );
        assert_eq!(t.duration, Some(172));
        assert_eq!(t.plays, Some(2_800));
    }

    #[test]
    fn search_pages_carry_their_rows_and_the_next_token() {
        let item = || json!({"musicResponsiveListItemRenderer": row(SEARCH_ROW)});
        let first = json!({"contents": {"tabbedSearchResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicShelfRenderer": {
            "contents": [item(), item()],
            "continuations": [{"nextContinuationData": {"continuation": "P2"}}],
        }}]}}}}]}}});
        let page = track_page(&first);
        assert_eq!(page.tracks.len(), 2);
        assert_eq!(page.continuation.as_deref(), Some("P2"));
        let more = json!({"continuationContents": {"musicShelfContinuation": {
            "contents": [item()],
            "continuations": [{"nextContinuationData": {"continuation": "P3"}}],
        }}});
        let page = track_page(&more);
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.continuation.as_deref(), Some("P3"));
        let appended = json!({"onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
            item(),
            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "P4"}}}},
        ]}}]});
        let page = track_page(&appended);
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.continuation.as_deref(), Some("P4"));
        let last =
            json!({"continuationContents": {"musicShelfContinuation": {"contents": [item()]}}});
        let page = track_page(&last);
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.continuation, None);
    }

    #[test]
    fn playlist_row_keeps_unlinked_artists() {
        let t = list_item(&row(PLAYLIST_ROW)).unwrap();
        assert_eq!(names(&t), ["R3HAB", "Jason Stephenson"]);
        assert_eq!(t.artists[0].id.as_deref(), Some("UCjpBcfMn2g8afa3XIZmS3mw"));
        assert_eq!(t.artists[1].id, None);
        assert_eq!(
            t.album.as_ref().and_then(|a| a.id.as_deref()),
            Some("MPREb_t6uDCi8Ljsr")
        );
        assert_eq!((t.duration, t.plays), (Some(112), Some(259_000)));
    }

    #[test]
    fn album_row_has_number_and_no_artists() {
        let t = list_item(&row(ALBUM_ROW)).unwrap();
        assert_eq!(
            (t.title.as_str(), t.track_nr, t.duration),
            ("Alone Again", Some(1), Some(251))
        );
        assert!(t.artists.is_empty());
    }

    #[test]
    fn quick_pick_artist_is_not_its_play_count() {
        let t = list_item(&row(QUICK_PICK)).unwrap();
        assert_eq!(names(&t), ["mei ehara"]);
        assert_eq!(t.plays, Some(37_000));
        assert_eq!(t.album.as_ref().map(|a| a.name.as_str()), Some("Sway"));
    }

    #[test]
    fn radio_item() {
        let v: Value = serde_json::from_str(PANEL_ITEM).unwrap();
        let t = panel_item(&v["playlistPanelVideoRenderer"]).unwrap();
        assert!(!t.id.is_empty() && !t.title.is_empty());
        assert!(!t.artists.is_empty() && t.album.is_some() && t.duration.is_some());
    }

    #[test]
    fn artist_search_row_becomes_a_round_card() {
        let c = list_card(&row(ARTIST_ROW)).unwrap();
        assert_eq!(c.target, Target::Artist("UClYV6hHlupm_S_ObS1W-DYw".into()));
        assert_eq!(
            (c.title.as_str(), c.subtitle.as_str(), c.round),
            ("The Weeknd", "239M monthly audience", true)
        );
    }

    #[test]
    fn album_header() {
        let v = json!({"contents": {"twoColumnBrowseResultsRenderer": {
            "tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicResponsiveHeaderRenderer": {
                "title": {"runs": [{"text": "After Hours"}]},
                "subtitle": {"runs": [{"text": "Album"}, {"text": " • "}, {"text": "2020"}]},
                "straplineTextOne": {"runs": [{"text": "The Weeknd", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCw"}}}]},
                "buttons": [{"musicPlayButtonRenderer": {"playNavigationEndpoint": {"watchPlaylistEndpoint": {"playlistId": "OLAK5uy_x"}}}},
                    {"menuRenderer": {"items": [{"menuNavigationItemRenderer": {"navigationEndpoint": {"watchPlaylistEndpoint": {"playlistId": "RDAMPLOLAK5uy_x"}}}}]}}]
            }}]}}}}],
            "secondaryContents": {"sectionListRenderer": {"contents": [{"musicShelfRenderer": {"contents": [serde_json::from_str::<Value>(ALBUM_ROW).unwrap()]}}]}}
        }}});
        let (a, videos) = parse_album(&v, "MPREb_x").unwrap();
        assert!(videos.is_empty());
        assert_eq!(a.subtitle, "Album • The Weeknd • 2020");
        assert_eq!(a.save_id.as_deref(), Some("OLAK5uy_x"));
        assert_eq!(a.mix.as_deref(), Some("RDAMPLOLAK5uy_x"));
        assert_eq!(album_playlist_id("MPREb_x").as_deref(), Some("OLAK5uy_x"));
        let t = &a.tracks[0];
        assert_eq!(t.artists[0].name, "The Weeknd");
        assert_eq!(
            t.album.as_ref().and_then(|l| l.id.as_deref()),
            Some("MPREb_x")
        );
    }

    #[test]
    fn album_card_menu_names_its_youtube_playlist() {
        let card = json!({"musicTwoRowItemRenderer": {
            "title": {"runs": [{"text": "Even In Arcadia"}]},
            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREbMENU",
                "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ALBUM"}}
            }},
            "menu": {"menuRenderer": {"items": [
                {"menuNavigationItemRenderer": {"navigationEndpoint": {"watchPlaylistEndpoint": {"playlistId": "RDAMPLOLAK5uy_mix"}}}},
                {"menuNavigationItemRenderer": {"navigationEndpoint": {"watchPlaylistEndpoint": {"playlistId": "OLAK5uy_album"}}}}
            ]}}
        }});
        assert_eq!(
            two_row(&card["musicTwoRowItemRenderer"]).unwrap().target,
            Target::Album("MPREbMENU".into())
        );
        assert_eq!(
            album_playlist_id("MPREbMENU").as_deref(),
            Some("OLAK5uy_album")
        );
    }

    fn album_row(id: &str, title: &str, kind: &str) -> Value {
        let watch = json!({"watchEndpoint": {"videoId": id, "watchEndpointMusicSupportedConfigs": {"watchEndpointMusicConfig": {"musicVideoType": kind}}}});
        json!({"musicResponsiveListItemRenderer": {
            "flexColumns": [{"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": title, "navigationEndpoint": watch}]}}}],
            "playlistItemData": {"videoId": id},
        }})
    }

    fn album_page(rows: &[(&str, &str, &str)]) -> Value {
        let rows: Vec<Value> = rows
            .iter()
            .map(|(id, title, kind)| album_row(id, title, kind))
            .collect();
        json!({"contents": {"twoColumnBrowseResultsRenderer": {
            "tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicResponsiveHeaderRenderer": {
                "title": {"runs": [{"text": "Whenever You Need Somebody"}]},
                "buttons": [{"musicPlayButtonRenderer": {"playNavigationEndpoint": {"watchPlaylistEndpoint": {"playlistId": "OLAK5uy_x"}}}}]
            }}]}}}}],
            "secondaryContents": {"sectionListRenderer": {"contents": [{"musicShelfRenderer": {"contents": rows}}]}}
        }}})
    }

    fn vr_album(title: &str, songs: &[(&str, &str, &str)]) -> Value {
        let contents: Vec<Value> = songs
            .iter()
            .map(|(id, t, len)| json!({"playlistPanelVideoRenderer": {"videoId": id, "title": {"runs": [{"text": t}]}, "lengthText": {"runs": [{"text": len}]}}}))
            .collect();
        json!({"contents": {"singleColumnWatchNextResults": {"playlist": {"playlist": {"title": title, "contents": contents}}}}})
    }

    const RICK_ROWS: [(&str, &str, &str); 3] = [
        (
            "dQw4w9WgXcQ",
            "Never Gonna Give You Up",
            "MUSIC_VIDEO_TYPE_OMV",
        ),
        (
            "BeyEGebJ1l4",
            "Whenever You Need Somebody",
            "MUSIC_VIDEO_TYPE_OMV",
        ),
        ("d0t04zd918U", "The Love Has Gone", "MUSIC_VIDEO_TYPE_ATV"),
    ];
    const RICK_SONGS: [(&str, &str, &str); 3] = [
        ("lYBUbBu4W08", "Never Gonna Give You Up", "3:34"),
        ("raBobo3GZYA", "Whenever You Need Somebody", "3:54"),
        ("d0t04zd918U", "The Love Has Gone", "4:21"),
    ];

    fn swapped(rows: &[(&str, &str, &str)], vr: &Value) -> Vec<String> {
        let (mut a, videos) = parse_album(&album_page(rows), "MPREb_x").unwrap();
        if let Some(songs) = album_songs(vr).filter(|s| s.len() == a.tracks.len()) {
            swap_songs(&mut a, &videos, &songs, None);
        }
        a.tracks.into_iter().map(|t| t.id).collect()
    }

    #[test]
    fn album_music_videos_become_the_albums_songs() {
        let (mut a, videos) = parse_album(&album_page(&RICK_ROWS), "MPREb_x").unwrap();
        assert_eq!(videos, [0, 1]);
        let songs =
            album_songs(&vr_album("Album - Whenever You Need Somebody", &RICK_SONGS)).unwrap();
        assert_eq!(swap_songs(&mut a, &videos, &songs, None), 2);
        assert_eq!(
            a.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["lYBUbBu4W08", "raBobo3GZYA", "d0t04zd918U"]
        );
        assert_eq!(
            (a.tracks[1].title.as_str(), a.tracks[1].duration),
            ("Whenever You Need Somebody", Some(234))
        );
    }

    #[test]
    fn album_in_another_language_is_matched_by_its_english_titles() {
        let rows = [
            (
                "34Na4j8AVgA",
                "スターボーイ（feat. ダフト・パンク）",
                "MUSIC_VIDEO_TYPE_OMV",
            ),
            (
                "diW6jXhLE0E",
                "パーティー・モンスター",
                "MUSIC_VIDEO_TYPE_OMV",
            ),
        ];
        let songs = album_songs(&vr_album(
            "Album - Starboy",
            &[
                ("aaaaaaaaaaa", "Starboy", "3:50"),
                ("bbbbbbbbbbb", "Party Monster", "4:09"),
            ],
        ))
        .unwrap();
        let (mut a, videos) = parse_album(&album_page(&rows), "MPREb_x").unwrap();
        assert_eq!(swap_songs(&mut a, &videos, &songs, None), 0);
        let english = [
            "Starboy (feat. Daft Punk)".to_owned(),
            "Party Monster".to_owned(),
        ];
        assert_eq!(swap_songs(&mut a, &videos, &songs, Some(&english)), 2);
        assert_eq!(
            (a.tracks[0].id.as_str(), a.tracks[0].title.as_str()),
            ("aaaaaaaaaaa", "スターボーイ（feat. ダフト・パンク）")
        );
    }

    #[test]
    fn album_songs_change_nothing_unless_they_line_up() {
        let vr = vr_album("Album - Whenever You Need Somebody", &RICK_SONGS);
        let listed = ["dQw4w9WgXcQ", "BeyEGebJ1l4", "d0t04zd918U"];
        assert_eq!(swapped(&RICK_ROWS[..2], &vr), listed[..2]);
        let mut renamed = RICK_ROWS;
        renamed[1].1 = "Whenever You Need Somebody (Radio Edit)";
        assert_eq!(
            swapped(&renamed, &vr),
            ["lYBUbBu4W08", "BeyEGebJ1l4", "d0t04zd918U"]
        );
        let mut other = RICK_SONGS;
        other[2].0 = "elsewhere";
        assert_eq!(
            swapped(
                &RICK_ROWS,
                &vr_album("Album - Whenever You Need Somebody", &other)
            )[2],
            "d0t04zd918U"
        );
        let top = vr_album("Song - Rick Astley", &RICK_SONGS);
        assert_eq!(album_songs(&top), None);
        assert_eq!(swapped(&RICK_ROWS, &top), listed);
    }

    #[test]
    fn titles_match_but_for_case_and_punctuation() {
        assert!(same_title(
            "The Less I Know The Better",
            "The Less I Know the Better"
        ));
        assert!(same_title("Don't Say Goodbye", "dont say goodbye"));
        assert!(same_title("Für Elise", "für  elise"));
        assert!(same_title("Levitating (feat. DaBaby)", "Levitating"));
        assert!(same_title("Stan [Featuring Dido]", "stan"));
        assert!(same_title("LOYALTY. (ft. Rihanna)", "LOYALTY."));
        assert!(!same_title("Levitating (Remix)", "Levitating"));
        assert!(!same_title("Mitwa", "Tere Mere Honthon Pe - Mitwa"));
        assert!(!same_title("", ""));
    }

    #[test]
    fn playlist_header_owner_count_and_next_page() {
        let v = json!({"contents": {"twoColumnBrowseResultsRenderer": {
            "tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicResponsiveHeaderRenderer": {
                "title": {"runs": [{"text": "Official Videos"}]},
                "secondSubtitle": {"runs": [{"text": "22M views"}, {"text": " • "}, {"text": "1,046 tracks"}]},
                "facepile": {"avatarStackViewModel": {"text": {"content": "The Weeknd"}, "rendererContext": {"commandContext": {"onTap": {"innertubeCommand": {"browseEndpoint": {"browseId": "UC0"}}}}}}}
            }}]}}}}],
            "secondaryContents": {"sectionListRenderer": {"contents": [{"musicPlaylistShelfRenderer": {"contents": [
                serde_json::from_str::<Value>(PLAYLIST_ROW).unwrap(),
                {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "NEXT"}}}}
            ]}}]}}
        }}});
        let (p, token, count) = parse_playlist(&v, "PLx").unwrap();
        assert_eq!(count, Some(1046));
        assert_eq!(p.byline(), "The Weeknd • 1046 songs");
        assert_eq!(p.artists[0].id.as_deref(), Some("UC0"));
        assert_eq!(p.tracks.len(), 1);
        assert_eq!(token.as_deref(), Some("NEXT"));
    }

    fn release_grid_card(id: &str) -> Value {
        json!({"musicTwoRowItemRenderer": {
            "title": {"runs": [{"text": id}]},
            "navigationEndpoint": {"browseEndpoint": {"browseId": id,
                "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ALBUM"}}
            }}
        }})
    }

    fn release_carousel(title: &str, params: &str, id: &str) -> Value {
        json!({"musicCarouselShelfRenderer": {
            "header": {"musicCarouselShelfBasicHeaderRenderer": {
                "title": {"runs": [{"text": title}]},
                "moreContentButton": {"buttonRenderer": {"navigationEndpoint": {
                    "browseEndpoint": {"browseId": "UCartist", "params": params}
                }}}
            }},
            "contents": [release_grid_card(id)]
        }})
    }

    fn release_sections(sections: Vec<Value>) -> Value {
        json!({"contents": {"singleColumnBrowseResultsRenderer": {"tabs": [
            {"tabRenderer": {"content": {"sectionListRenderer": {"contents": sections}}}}
        ]}}})
    }

    fn release_artist() -> ArtistPage {
        let mut artist = release_sections(vec![
            release_carousel("Albums", "albums-params", "MPREbALBUM"),
            release_carousel("Singles & EPs", "singles-params", "MPREbSINGLE"),
        ]);
        artist["header"] =
            json!({"musicImmersiveHeaderRenderer": {"title": {"runs": [{"text": "Artist"}]}}});
        parse_artist(&artist, "UCartist").unwrap()
    }

    #[test]
    fn artist_release_shelf_keeps_the_browse_endpoint_and_pages_the_grid() {
        let mut artist = release_artist();
        let source = artist.releases[1].start().unwrap();
        assert_eq!(
            (
                source.browse_id.as_str(),
                source.params.as_str(),
                source.single
            ),
            ("UCartist", "singles-params", true)
        );

        let first = release_sections(vec![
            json!({"gridRenderer": {"items": [release_grid_card("MPREbSECOND")],
                "continuations": [{"nextContinuationData": {"continuation": "PAGE2"}}]
            }}),
        ]);
        let (cards, next) = parse_artist_releases(&first, None).unwrap();
        assert!(
            matches!(&cards[..], [Card { target: Target::Album(id), .. }] if id == "MPREbSECOND")
        );
        assert_eq!(next.as_deref(), Some("PAGE2"));
    }

    #[test]
    fn a_failed_album_page_does_not_block_singles_or_a_retry() {
        let mut artist = release_artist();
        let link = Link {
            name: artist.name.clone(),
            id: Some(artist.id.clone()),
        };
        let albums = artist.releases[0].start().unwrap();
        assert!(artist.releases[0].start().is_none());
        let singles = artist.releases[1].start().unwrap();
        assert_ne!(albums.params, singles.params);
        artist.releases[0].finish(None, &link);
        assert!(matches!(
            artist.releases[0].load,
            ArtistReleaseLoad::Failed(_)
        ));
        assert!(matches!(
            artist.releases[1].load,
            ArtistReleaseLoad::Loading(_)
        ));
    }

    #[test]
    fn counts_and_lengths() {
        assert_eq!(count("3.6B plays"), Some(3_600_000_000));
        assert_eq!(count("40.1M"), Some(40_100_000));
        assert_eq!(count("1,234 views"), Some(1_234));
        assert_eq!(parse_duration("1:02:03"), Some(3723));
        assert!(!looks_like_duration("Blinding Lights"));
    }

    #[test]
    fn counts_in_other_languages() {
        assert_eq!(count("再生回数 966万 回"), Some(9_660_000));
        assert_eq!(count("月間視聴者数: 1.56億 人"), Some(156_000_000));
        assert_eq!(count("1968回視聴"), Some(1_968));
        assert_eq!(count("조회수 3.2만회"), Some(32_000));
        assert_eq!(count("1,2 Mio. Aufrufe"), Some(1_200_000));
        assert_eq!(count("12.345 Aufrufe"), Some(12_345));
        assert_eq!(count("1.5"), None);
    }

    #[test]
    fn years_and_song_counts_in_other_languages() {
        assert!(is_year("2020") && is_year("2024年") && is_year("2024년"));
        assert!(!is_year("20245") && !is_year("2020s") && !is_year("3:05") && !is_year("2024!"));
        let subtitle = |parts: &[&str]| json!({"runs": parts.iter().map(|t| json!({"text": t})).collect::<Vec<_>>()});
        assert_eq!(
            song_count(&subtitle(&["39 曲", " • ", "2 時間 28 分"])),
            Some(39)
        );
        assert_eq!(
            song_count(&subtitle(&[
                "1.2K views",
                " • ",
                "39 songs",
                " • ",
                "2+ hours"
            ])),
            Some(39)
        );
    }

    #[test]
    fn a_radio_is_its_songs_or_its_videos_when_it_has_only_those() {
        let t = |id: &str| Track {
            id: id.into(),
            title: id.into(),
            artists: Vec::new(),
            ..Default::default()
        };
        let ids = |items: &[(Track, bool)]| {
            radio_tracks(items)
                .map(|t| t.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&[(t("a"), false), (t("v"), true), (t("b"), false)]),
            ["a", "b"]
        );
        assert_eq!(ids(&[(t("v1"), true), (t("v2"), true)]), ["v1", "v2"]);
        assert!(ids(&[]).is_empty());
    }

    #[test]
    fn explicit_songs_are_marked_in_rows_radio_and_cards() {
        let badge =
            |icon: &str| json!([{"musicInlineBadgeRenderer": {"icon": {"iconType": icon}}}]);
        let mut r =
            album_row("x", "Song", "MUSIC_VIDEO_TYPE_ATV")["musicResponsiveListItemRenderer"]
                .clone();
        assert!(!list_item(&r).unwrap().explicit);
        r["badges"] = badge("MUSIC_EXPLICIT_BADGE");
        assert!(list_item(&r).unwrap().explicit);
        let card = json!({"title": {"runs": [{"text": "Song"}]}, "navigationEndpoint": {"watchEndpoint": {"videoId": "x"}}, "subtitleBadges": badge("MUSIC_EXPLICIT_BADGE")});
        assert!(matches!(two_row(&card).unwrap().target, Target::Song(t) if t.explicit));
    }

    #[test]
    fn related_tab_finds_mptr_browse_id_regardless_of_language() {
        let watch = json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [
                                {"tabRenderer": {"title": "Up next", "content": {"musicQueueRenderer": {}}}},
                                {"tabRenderer": {"title": "Paroles", "endpoint": {"browseEndpoint": {"browseId": "MPLYt_abc"}}}},
                                {"tabRenderer": {"title": "Similaires", "endpoint": {"browseEndpoint": {"browseId": "MPTRt_xyz"}}}}
                            ]
                        }
                    }
                }
            }
        });
        assert_eq!(related_browse_id(&watch), Some("MPTRt_xyz"));
    }

    #[test]
    fn parse_related_extracts_song_playlist_and_artist_shelves() {
        let page = json!({
            "contents": {
                "sectionListRenderer": {
                    "contents": [
                        {
                            "musicCarouselShelfRenderer": {
                                "header": {"musicCarouselShelfBasicHeaderRenderer": {"title": {"runs": [{"text": "You might also like"}]}}},
                                "contents": [
                                    {
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": {"videoId": "vid1"},
                                            "flexColumns": [
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Track One"}]}}},
                                                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Artist A", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCartistA"}}}]}}}
                                            ]
                                        }
                                    }
                                ]
                            }
                        }
                    ]
                }
            }
        });
        let shelves = parse_related(&page);
        assert_eq!(shelves.len(), 1);
        assert_eq!(shelves[0].title, "You might also like");
        assert!(
            matches!(&shelves[0].kind, ShelfKind::Songs { tracks, .. } if tracks.len() == 1 && tracks[0].id == "vid1")
        );
    }

    #[test]
    fn a_music_video_title_loses_its_video_markings() {
        assert_eq!(
            song_title("Ghostbusters (Official HD Video)"),
            "Ghostbusters"
        );
        assert_eq!(song_title("Take On Me (Official Video) [4K]"), "Take On Me");
        assert_eq!(song_title("Bad Guy | Official Lyric Video"), "Bad Guy");
    }

    #[test]
    fn the_song_of_a_music_video_is_found_by_a_sure_match_only() {
        let song = |title: &str, artists: &[&str], secs: u32| Track {
            id: title.into(),
            title: title.into(),
            artists: artists
                .iter()
                .map(|a| Link {
                    name: a.to_string(),
                    id: None,
                })
                .collect(),
            duration: Some(secs),
            ..Default::default()
        };
        let video = |title: &str, artists: &[&str], secs: u32| Track {
            music_video: true,
            ..song(title, artists, secs)
        };
        assert!(same_song(
            &video("Never Gonna Give You Up", &["Rick Astley"], 214),
            &song("Never Gonna Give You Up", &["Rick Astley"], 214)
        ));
        assert!(!same_song(
            &video("Take On Me", &["a-ha"], 244),
            &song("Take On Me (Live)", &["a-ha"], 240)
        ));
    }
}
