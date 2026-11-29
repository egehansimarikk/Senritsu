use senritsu_core::{
    AccountProfile, AccountSubscription, AlbumSummary, ArtistSummary, CollectionDetail, HomeFeed,
    HomeSection, LibraryData, LyricLine, Lyrics, PlaylistSummary, SearchFilter, SearchResultItem,
    SearchResults, Track,
};
use serde_json::Value;

/// Recursively collects text runs from a YouTube InnerTube `runs` array or `simpleText`.
fn extract_text(val: &Value) -> Option<String> {
    if let Some(s) = val.get("simpleText").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    if let Some(runs) = val.get("runs").and_then(Value::as_array) {
        let joined: String = runs
            .iter()
            .filter_map(|r| r.get("text").and_then(Value::as_str))
            .collect();
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    None
}

/// Standard YouTube thumbnail fallback when InnerTube omits a track's thumbnail URL.
pub fn fallback_track_thumbnail(video_id: &str) -> String {
    format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")
}

/// Normalizes a raw InnerTube thumbnail URL:
/// - Prepends `https:` for protocol-relative `//...` URLs
/// - Upgrades small Google artwork URLs (`lh3.googleusercontent.com` / `yt3.ggpht.com`) to
///   crisp square `=w544-h544-l90-rj` JPEG artwork when their width is `< 226` or missing.
pub fn normalize_thumbnail_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut url = if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        return None;
    };

    let is_google_art = url.contains("lh3.googleusercontent.com/")
        || url.contains("yt3.googleusercontent.com/")
        || url.contains("yt3.ggpht.com/")
        || url.contains("lh3.ggpht.com/");
    if is_google_art {
        // Google CDN artwork URLs take trailing `=w<W>-h<H>-...` sizing params after the path.
        if let Some(eq_pos) = url.rfind('=') {
            let suffix = &url[eq_pos + 1..];
            // Only rewrite if this `=` belongs to a Google resize spec (not a query param)
            if !url[..eq_pos].contains('?') && (suffix.starts_with('w') || suffix.starts_with('s')) {
                let parsed_w = suffix
                    .strip_prefix('w')
                    .or_else(|| suffix.strip_prefix('s'))
                    .and_then(|rest| {
                        let digits: String =
                            rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                        digits.parse::<u32>().ok()
                    });
                if parsed_w.is_none_or(|w| w < 226) {
                    url.truncate(eq_pos);
                    url.push_str("=w544-h544-l90-rj");
                }
            }
        } else if !url.contains('?') {
            url.push_str("=w544-h544-l90-rj");
        }
    }

    Some(url)
}

/// Searches all standard InnerTube thumbnail paths and selects the best high-resolution URL
/// (preferring entries with `width >= 226` or the largest/last entry in the array).
pub fn extract_best_thumbnail(val: &Value) -> Option<String> {
    const THUMB_POINTERS: &[&str] = &[
        "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnailRenderer/croppedSquareThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnail/thumbnails",
        "/videoDetails/thumbnail/thumbnails",
        "/thumbnails",
    ];

    let thumbs = THUMB_POINTERS
        .iter()
        .find_map(|ptr| val.pointer(ptr).and_then(Value::as_array))
        .filter(|arr| !arr.is_empty())?;

    // Prefer the highest-resolution thumbnail with width >= 226; otherwise fall back to the
    // widest entry or `last()` in the array.
    let best = thumbs
        .iter()
        .filter(|t| t.get("url").and_then(Value::as_str).is_some())
        .max_by_key(|t| {
            let w = t.get("width").and_then(Value::as_u64).unwrap_or(0);
            let meets_target = u8::from(w >= 226);
            (meets_target, w)
        })
        .or_else(|| thumbs.last())?;

    let raw_url = best.get("url").and_then(Value::as_str)?;
    normalize_thumbnail_url(raw_url)
}

fn parse_duration_str(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    match parts.as_slice() {
        [m, s] => Some(m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok()?),
        [h, m, s] => Some(
            h.parse::<u64>().ok()? * 3600 + m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok()?,
        ),
        _ => None,
    }
}

fn is_media_type_label(part: &str) -> bool {
    let lower = part.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "song"
            | "video"
            | "single"
            | "ep"
            | "album"
            | "podcast"
            | "episode"
            | "playlist"
            | "tekli"
            | "albüm"
            | "bölüm"
            | "çalma listesi"
    ) || part.trim().eq_ignore_ascii_case("Şarkı")
        || part.trim() == "Şarkı"
        || part.trim() == "şarkı"
        || lower.ends_with(" views")
        || lower.ends_with(" plays")
        || lower.ends_with(" görüntüleme")
        || lower.ends_with(" oynatma")
        || lower.ends_with(" dinleme")
}

/// Extracts a track duration (in seconds) from any InnerTube duration field:
/// `fixedColumns`, `lengthText`, `overlay` / `thumbnailOverlay` time status badges, or `subtitle`.
fn extract_duration_from_item(item: &Value) -> Option<u64> {
    if let Some(fixed_cols) = item.get("fixedColumns").and_then(Value::as_array) {
        for col in fixed_cols {
            if let Some(txt) = col
                .pointer("/musicResponsiveListItemFixedColumnRenderer/text")
                .and_then(extract_text)
                && let Some(secs) = parse_duration_str(&txt)
                && secs > 0
            {
                return Some(secs);
            }
        }
    }

    for ptr in [
        "/lengthText",
        "/overlay/thumbnailOverlayTimeStatusRenderer/text",
        "/thumbnailOverlay/thumbnailOverlayTimeStatusRenderer/text",
        "/thumbnailOverlays/0/thumbnailOverlayTimeStatusRenderer/text",
    ] {
        if let Some(txt) = item.pointer(ptr).and_then(extract_text)
            && let Some(secs) = parse_duration_str(&txt)
            && secs > 0
        {
            return Some(secs);
        }
    }

    if let Some(overlays) = item.get("thumbnailOverlays").and_then(Value::as_array) {
        for ov in overlays {
            if let Some(txt) = ov
                .pointer("/thumbnailOverlayTimeStatusRenderer/text")
                .and_then(extract_text)
                && let Some(secs) = parse_duration_str(&txt)
                && secs > 0
            {
                return Some(secs);
            }
        }
    }

    if let Some(sub) = item.get("subtitle").and_then(extract_text) {
        for part in sub.split(" • ") {
            if let Some(secs) = parse_duration_str(part)
                && secs > 0
            {
                return Some(secs);
            }
        }
    }

    None
}

/// Extracts `playlistSetVideoId` (needed for removing or reordering a track inside a user playlist).
fn extract_set_video_id(item: &Value) -> Option<String> {
    if let Some(id) = item
        .pointer("/playlistItemData/playlistSetVideoId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return Some(id.to_string());
    }

    if let Some(menu_items) = item
        .pointer("/menu/menuRenderer/items")
        .and_then(Value::as_array)
    {
        for mi in menu_items {
            if let Some(id) = mi
                .pointer("/menuServiceItemRenderer/serviceEndpoint/playlistEditEndpoint/actions/0/setVideoId")
                .or_else(|| {
                    mi.pointer("/menuServiceItemRenderer/serviceEndpoint/removeFromPlaylistEndpoint/setVideoId")
                })
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return Some(id.to_string());
            }
        }
    }

    None
}

fn is_valid_yt_video_id(id: &str) -> bool {
    let trimmed = id.trim();
    trimmed.len() == 11
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse_responsive_track(item: &Value) -> Option<Track> {
    let video_id = item
        .pointer("/playlistItemData/videoId")
        .or_else(|| {
            item.pointer(
                "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .or_else(|| {
            item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint/videoId")
        })
        .and_then(Value::as_str)
        .filter(|id| is_valid_yt_video_id(id))?
        .to_string();

    let flex_cols = item.get("flexColumns").and_then(Value::as_array)?;
    let title = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .and_then(extract_text)?;

    let subtitle_raw = flex_cols
        .get(1)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .and_then(extract_text)
        .unwrap_or_default();

    let col2_raw = flex_cols
        .get(2)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .and_then(extract_text);

    let parts: Vec<&str> = subtitle_raw
        .split(" • ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let mut artists = Vec::new();
    let mut album = None;
    let mut duration_secs = None;

    for part in parts {
        if let Some(secs) = parse_duration_str(part)
            && secs > 0
        {
            duration_secs = Some(secs);
        } else if is_media_type_label(part) {
            continue;
        } else if artists.is_empty() {
            artists.push(part.to_string());
        } else if album.is_none() {
            album = Some(part.to_string());
        }
    }

    if let Some(c2) = col2_raw {
        if duration_secs.is_none()
            && let Some(secs) = parse_duration_str(&c2)
            && secs > 0
        {
            duration_secs = Some(secs);
        } else if album.is_none()
            && parse_duration_str(&c2).is_none()
            && !is_media_type_label(&c2)
            && !c2.is_empty()
        {
            album = Some(c2);
        }
    }

    if duration_secs.is_none() {
        duration_secs = extract_duration_from_item(item);
    }

    let thumbnail_url = extract_best_thumbnail(item)
        .or_else(|| Some(fallback_track_thumbnail(&video_id)));

    Some(Track {
        video_id,
        title,
        artists,
        album,
        duration_secs,
        thumbnail_url,
        accent_hint: None,
        is_explicit: item.get("badges").is_some(),
        set_video_id: extract_set_video_id(item),
    })
}

fn parse_two_row_track(item: &Value) -> Option<Track> {
    let video_id = item
        .pointer("/navigationEndpoint/watchEndpoint/videoId")
        .or_else(|| {
            item.pointer(
                "/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .or_else(|| {
            item.pointer(
                "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .or_else(|| {
            item.pointer("/title/runs/0/navigationEndpoint/watchEndpoint/videoId")
        })
        .and_then(Value::as_str)
        .filter(|id| is_valid_yt_video_id(id))?
        .to_string();

    let title = item.get("title").and_then(extract_text)?;
    let subtitle = item
        .get("subtitle")
        .and_then(extract_text)
        .unwrap_or_default();

    let mut artists = Vec::new();
    let mut duration_secs = None;
    for part in subtitle.split(" • ").map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(secs) = parse_duration_str(part)
            && secs > 0
        {
            duration_secs = Some(secs);
        } else if is_media_type_label(part) {
            continue;
        } else if artists.is_empty() {
            artists.push(part.to_string());
        }
    }

    if duration_secs.is_none() {
        duration_secs = extract_duration_from_item(item);
    }

    let thumbnail_url = extract_best_thumbnail(item)
        .or_else(|| Some(fallback_track_thumbnail(&video_id)));

    Some(Track {
        video_id,
        title,
        artists,
        album: None,
        duration_secs,
        thumbnail_url,
        accent_hint: None,
        is_explicit: false,
        set_video_id: extract_set_video_id(item),
    })
}

fn collect_tracks_recursive(node: &Value, out: &mut Vec<Track>) {
    match node {
        Value::Object(map) => {
            if let Some(item) = map.get("musicResponsiveListItemRenderer")
                && let Some(track) = parse_responsive_track(item)
            {
                out.push(track);
                return;
            }
            if let Some(item) = map.get("musicTwoRowItemRenderer")
                && let Some(track) = parse_two_row_track(item)
            {
                out.push(track);
                return;
            }
            for v in map.values() {
                collect_tracks_recursive(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_tracks_recursive(v, out);
            }
        }
        _ => {}
    }
}

pub fn parse_home_feed(root: &Value) -> HomeFeed {
    let mut sections = Vec::new();
    let shelves = root
        .pointer(
            "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents",
        )
        .and_then(Value::as_array);

    if let Some(shelves) = shelves {
        for shelf in shelves {
            let renderer = shelf
                .get("musicCarouselShelfRenderer")
                .or_else(|| shelf.get("musicShelfRenderer"))
                .or_else(|| shelf.get("musicGridRenderer"))
                .or_else(|| shelf.get("gridRenderer"))
                .or_else(|| shelf.get("musicTastebuilderShelfRenderer"));
            if let Some(r) = renderer {
                let title = r
                    .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                    .or_else(|| r.pointer("/header/gridHeaderRenderer/title"))
                    .or_else(|| r.get("title"))
                    .and_then(extract_text)
                    .unwrap_or_else(|| "Recommended".to_string());
                let subtitle = r
                    .pointer("/header/musicCarouselShelfBasicHeaderRenderer/strapline")
                    .and_then(extract_text);
                let mut tracks = Vec::new();
                if let Some(contents) = r.get("contents").or_else(|| r.get("items")) {
                    collect_tracks_recursive(contents, &mut tracks);
                }
                if !tracks.is_empty() {
                    sections.push(HomeSection {
                        title,
                        subtitle,
                        tracks,
                    });
                }
            }
        }
    }

    HomeFeed { sections }
}

/// Recursively locates an InnerTube `browse` continuation token across all known shapes:
/// - `continuations[0].nextContinuationData.continuation`
/// - `continuations[0].nextRadioContinuationData.continuation`
/// - `continuationItemRenderer.continuationEndpoint.continuationCommand.token`
/// - `continuationEndpoint.continuationCommand.token`
pub fn extract_continuation_token(node: &Value) -> Option<String> {
    extract_continuation_token_depth(node, 0)
}

fn extract_continuation_token_depth(node: &Value, depth: usize) -> Option<String> {
    if depth > 28 {
        return None;
    }
    match node {
        Value::Object(map) => {
            if let Some(conts) = map.get("continuations").and_then(Value::as_array) {
                for c in conts {
                    if let Some(tok) = c
                        .pointer("/nextContinuationData/continuation")
                        .or_else(|| c.pointer("/nextRadioContinuationData/continuation"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(tok.to_string());
                    }
                }
            }
            if let Some(tok) = map
                .get("continuationItemRenderer")
                .and_then(|r| r.pointer("/continuationEndpoint/continuationCommand/token"))
                .or_else(|| {
                    map.get("continuationEndpoint")
                        .and_then(|e| e.pointer("/continuationCommand/token"))
                })
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return Some(tok.to_string());
            }
            for v in map.values() {
                if let Some(tok) = extract_continuation_token_depth(v, depth + 1) {
                    return Some(tok);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(tok) = extract_continuation_token_depth(v, depth + 1) {
                    return Some(tok);
                }
            }
            None
        }
        _ => None,
    }
}

/// Locates ONLY the primary `musicPlaylistShelfRenderer` inside a playlist / Liked Songs
/// `browse` response, completely ignoring trailing `musicShelfRenderer` ("Suggested songs")
/// and `musicCarouselShelfRenderer` ("Related") shelves.
fn find_playlist_shelf(node: &Value) -> Option<&Value> {
    if let Some(shelves) = node
        .pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents")
        .or_else(|| {
            node.pointer(
                "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents",
            )
        })
        .and_then(Value::as_array)
    {
        for shelf in shelves {
            if let Some(pl) = shelf.get("musicPlaylistShelfRenderer") {
                return Some(pl);
            }
        }
        return None;
    }

    find_key_recursive(node, "musicPlaylistShelfRenderer", 0)
}

/// Locates ONLY the primary tracklist `musicShelfRenderer` inside an album (`MPREb_`)
/// `browse` response, ignoring trailing `musicCarouselShelfRenderer` recommendation shelves.
fn find_album_shelf(node: &Value) -> Option<&Value> {
    if let Some(shelves) = node
        .pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents")
        .or_else(|| {
            node.pointer(
                "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents",
            )
        })
        .and_then(Value::as_array)
    {
        for shelf in shelves {
            if let Some(s) = shelf.get("musicShelfRenderer") {
                return Some(s);
            }
        }
        return None;
    }

    find_key_recursive(node, "musicShelfRenderer", 0)
}

fn find_key_recursive<'a>(node: &'a Value, target_key: &str, depth: usize) -> Option<&'a Value> {
    if depth > 20 {
        return None;
    }
    match node {
        Value::Object(map) => {
            if let Some(found) = map.get(target_key) {
                return Some(found);
            }
            for v in map.values() {
                if let Some(found) = find_key_recursive(v, target_key, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_key_recursive(v, target_key, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

/// Parses a `youtubei/v1/browse` continuation response into `(tracks, next_continuation_token)`,
/// reading strictly from `continuationContents.musicPlaylistShelfContinuation.contents` or
/// `onResponseReceivedActions[*].appendContinuationItemsAction.continuationItems` so suggestion
/// shelves are never mixed into playlist tracks.
pub fn parse_continuation_tracks(root: &Value) -> (Vec<Track>, Option<String>) {
    let mut tracks = Vec::new();
    let mut next_token: Option<String> = None;

    if let Some(shelf) = root.pointer("/continuationContents/musicPlaylistShelfContinuation") {
        if let Some(contents) = shelf.get("contents") {
            collect_tracks_recursive(contents, &mut tracks);
        }
        next_token = extract_continuation_token(shelf);
    }

    if let Some(actions) = root
        .get("onResponseReceivedActions")
        .and_then(Value::as_array)
    {
        for action in actions {
            if let Some(items) = action.pointer("/appendContinuationItemsAction/continuationItems") {
                collect_tracks_recursive(items, &mut tracks);
                if next_token.is_none() {
                    next_token = extract_continuation_token(items);
                }
            }
        }
    }

    (tracks, next_token)
}

/// Parses a YouTube Music playlist or album detail response from `youtubei/v1/browse`
/// and returns `(CollectionDetail, next_continuation_token)`.
pub fn parse_collection_detail_page(
    browse_id: &str,
    root: &Value,
) -> (CollectionDetail, Option<String>) {
    // Support classic single-column, modern two-column, and Artist (`UC...`) browse headers.
    let header = root
        .pointer("/header/musicDetailHeaderRenderer")
        .or_else(|| root.pointer("/header/musicResponsiveHeaderRenderer"))
        .or_else(|| root.pointer("/header/musicImmersiveHeaderRenderer"))
        .or_else(|| root.pointer("/header/musicVisualHeaderRenderer"))
        .or_else(|| {
            root.pointer(
                "/header/musicEditablePlaylistDetailHeaderRenderer/header/musicDetailHeaderRenderer",
            )
        })
        .or_else(|| {
            root.pointer(
                "/header/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer",
            )
        })
        .or_else(|| {
            root.pointer(
                "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer",
            )
        })
        .or_else(|| {
            root.pointer(
                "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer",
            )
        });

    let title = header
        .and_then(|h| h.get("title"))
        .and_then(extract_text)
        .unwrap_or_else(|| "Playlist".to_string());

    let subtitle = header
        .and_then(|h| {
            h.get("subtitle")
                .or_else(|| h.get("monthlyListenerCount"))
                .or_else(|| {
                    h.pointer("/subscriptionButton/subscribeButtonRenderer/subscriberCountText")
                })
                .or_else(|| {
                    h.pointer("/subscriptionButton/subscribeButtonRenderer/longSubscriberCountText")
                })
        })
        .and_then(extract_text)
        .unwrap_or_default();

    let second_subtitle = header
        .and_then(|h| h.get("secondSubtitle"))
        .and_then(extract_text);

    let full_subtitle = match (subtitle.is_empty(), second_subtitle) {
        (false, Some(sec)) if !sec.is_empty() => format!("{subtitle} • {sec}"),
        (true, Some(sec)) => sec,
        _ => subtitle,
    };

    let description = header
        .and_then(|h| {
            h.get("description")
                .or_else(|| h.pointer("/description/musicDescriptionShelfRenderer/description"))
        })
        .and_then(extract_text);

    let mut thumbnail_url = header.and_then(extract_best_thumbnail);

    let has_editable_header = root
        .pointer("/header/musicEditablePlaylistDetailHeaderRenderer")
        .is_some()
        || root
            .pointer(
                "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicEditablePlaylistDetailHeaderRenderer",
            )
            .is_some();
    let is_album = browse_id.starts_with("MPREb_") || browse_id.starts_with("OLAK");
    let is_artist = browse_id.starts_with("UC");
    let is_liked_list =
        browse_id == "VLLM" || browse_id == "LM" || browse_id == "FEmusic_liked_videos";

    let mut tracks = Vec::new();
    let mut related_albums = Vec::new();
    let next_continuation: Option<String>;

    if is_artist {
        if let Some(song_shelf) = find_album_shelf(root) {
            if let Some(contents) = song_shelf.get("contents") {
                collect_tracks_recursive(contents, &mut tracks);
            }
            next_continuation = extract_continuation_token(song_shelf);
        } else {
            next_continuation = None;
        }
        collect_albums_recursive(root, &title, &mut related_albums);
    } else if is_album {
        if let Some(album_shelf) = find_album_shelf(root) {
            if let Some(contents) = album_shelf.get("contents") {
                collect_tracks_recursive(contents, &mut tracks);
            }
            next_continuation = extract_continuation_token(album_shelf);
        } else {
            next_continuation = None;
        }
    } else if let Some(playlist_shelf) = find_playlist_shelf(root) {
        if let Some(contents) = playlist_shelf.get("contents") {
            collect_tracks_recursive(contents, &mut tracks);
        }
        next_continuation = extract_continuation_token(playlist_shelf);

        // In user-owned playlists (and any playlist where items carry `setVideoId`),
        // strictly keep only genuine playlist entries (`set_video_id.is_some()`) so
        // inline recommendation items without `setVideoId` can never leak into the list.
        if !is_liked_list && (has_editable_header || tracks.iter().any(|t| t.set_video_id.is_some())) {
            tracks.retain(|t| t.set_video_id.is_some());
        }
    } else {
        // Empty playlist with no `musicPlaylistShelfRenderer` (only "Suggested songs" below)
        next_continuation = None;
    }

    if thumbnail_url.is_none() {
        thumbnail_url = tracks.first().and_then(|t| t.thumbnail_url.clone());
    }

    // For albums where individual tracks omit artist/album/thumbnail, inherit from header cleanly.
    let fallback_artist = header
        .and_then(|h| h.get("straplineTextOne"))
        .and_then(extract_text);
    for track in &mut tracks {
        if track.artists.is_empty()
            && let Some(ref artist) = fallback_artist
        {
            track.artists.push(artist.clone());
        }
        if track.album.is_none() && browse_id.starts_with("MPREb_") {
            track.album = Some(title.clone());
        }
        // If track only has a generic ytimg fallback and album has a crisp header cover, prefer header
        if track.thumbnail_url.is_none()
            || (browse_id.starts_with("MPREb_")
                && thumbnail_url.is_some()
                && track
                    .thumbnail_url
                    .as_deref()
                    .is_some_and(|u| u.contains("i.ytimg.com")))
        {
            track.thumbnail_url = thumbnail_url
                .clone()
                .or_else(|| Some(fallback_track_thumbnail(&track.video_id)));
        }
    }

    let is_editable = !is_liked_list
        && !is_album
        && !is_artist
        && (has_editable_header || tracks.iter().any(|t| t.set_video_id.is_some()));

    let detail = CollectionDetail {
        browse_id: browse_id.to_string(),
        title,
        subtitle: full_subtitle,
        description,
        thumbnail_url,
        tracks,
        related_albums,
        is_editable,
    };

    (detail, next_continuation)
}

fn collect_albums_recursive(node: &Value, default_artist: &str, out: &mut Vec<AlbumSummary>) {
    match node {
        Value::Object(map) => {
            if let Some(item) = map.get("musicTwoRowItemRenderer")
                && let Some(browse_id) = item
                    .pointer("/navigationEndpoint/browseEndpoint/browseId")
                    .and_then(Value::as_str)
                && (browse_id.starts_with("MPREb_") || browse_id.starts_with("OLAK"))
                && let Some(title) = item.get("title").and_then(extract_text)
                && !out.iter().any(|a| a.browse_id == browse_id)
            {
                let sub = item
                    .get("subtitle")
                    .and_then(extract_text)
                    .unwrap_or_default();
                out.push(AlbumSummary {
                    browse_id: browse_id.to_string(),
                    title,
                    artist: if sub.is_empty() {
                        default_artist.to_string()
                    } else {
                        sub
                    },
                    year: None,
                    thumbnail_url: extract_best_thumbnail(item),
                });
                return;
            }
            for v in map.values() {
                collect_albums_recursive(v, default_artist, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_albums_recursive(v, default_artist, out);
            }
        }
        _ => {}
    }
}

/// Parses a YouTube Music playlist or album detail response (first page only).
pub fn parse_collection_detail(browse_id: &str, root: &Value) -> CollectionDetail {
    parse_collection_detail_page(browse_id, root).0
}

/// Extracts dynamic YouTube Music search filter `params` from `chipCloudRenderer.chips`
/// (`chipCloudChipRenderer.navigationEndpoint.searchEndpoint.params`).
pub fn extract_search_chip_params(root: &Value) -> std::collections::HashMap<SearchFilter, String> {
    let mut map = std::collections::HashMap::new();
    collect_search_chips(root, &mut map, 0);
    map
}

fn collect_search_chips(
    node: &Value,
    out: &mut std::collections::HashMap<SearchFilter, String>,
    depth: usize,
) {
    if depth > 24 {
        return;
    }
    match node {
        Value::Object(obj) => {
            if let Some(chip) = obj.get("chipCloudChipRenderer") {
                if let Some(params) = chip
                    .pointer("/navigationEndpoint/searchEndpoint/params")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let label = chip
                        .get("text")
                        .and_then(extract_text)
                        .unwrap_or_default()
                        .to_lowercase();
                    let filter = if params.starts_with("EgWKAQII")
                        || label == "songs"
                        || label == "şarkılar"
                        || label == "曲"
                    {
                        Some(SearchFilter::Songs)
                    } else if params.starts_with("EgWKAQIY")
                        || label == "albums"
                        || label == "albümler"
                        || label == "アルバム"
                    {
                        Some(SearchFilter::Albums)
                    } else if params.starts_with("EgWKAQIg")
                        || label == "artists"
                        || label == "sanatçılar"
                        || label == "アーティスト"
                    {
                        Some(SearchFilter::Artists)
                    } else if params.starts_with("EgWKAQIo")
                        || params.starts_with("EgeKAQQoADg")
                        || label.contains("playlist")
                        || label.contains("çalma list")
                        || label.contains("プレイリスト")
                    {
                        Some(SearchFilter::Playlists)
                    } else {
                        None
                    };
                    if let Some(f) = filter {
                        out.entry(f).or_insert_with(|| params.to_string());
                    }
                }
                return;
            }
            for v in obj.values() {
                collect_search_chips(v, out, depth + 1);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_search_chips(v, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn parse_card_shelf_top_result(card: &Value, filter: SearchFilter) -> Option<SearchResultItem> {
    let title = card.get("title").and_then(extract_text)?;
    let subtitle = card
        .get("subtitle")
        .and_then(extract_text)
        .unwrap_or_default();
    let thumbnail_url = extract_best_thumbnail(card);

    let on_tap = card
        .get("onTap")
        .or_else(|| card.pointer("/title/runs/0/navigationEndpoint"));

    if let Some(video_id) = on_tap
        .and_then(|e| e.pointer("/watchEndpoint/videoId"))
        .and_then(Value::as_str)
        .filter(|id| is_valid_yt_video_id(id))
        && !matches!(
            filter,
            SearchFilter::Albums | SearchFilter::Artists | SearchFilter::Playlists
        )
    {
        let mut artists = Vec::new();
        let mut duration_secs = None;
        for part in subtitle.split(" • ").map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(secs) = parse_duration_str(part)
                && secs > 0
            {
                duration_secs = Some(secs);
            } else if !is_media_type_label(part) && artists.is_empty() {
                artists.push(part.to_string());
            }
        }
        return Some(SearchResultItem::Song(Track {
            video_id: video_id.to_string(),
            title,
            artists,
            album: None,
            duration_secs,
            thumbnail_url: thumbnail_url.or_else(|| Some(fallback_track_thumbnail(video_id))),
            accent_hint: None,
            is_explicit: false,
            set_video_id: None,
        }));
    }

    let browse_id = on_tap
        .and_then(|e| e.pointer("/browseEndpoint/browseId"))
        .and_then(Value::as_str)?;
    let page_type = on_tap
        .and_then(|e| {
            e.pointer("/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        })
        .and_then(Value::as_str);

    classify_browse_item(browse_id, page_type, title, subtitle, thumbnail_url, filter)
}

fn classify_browse_item(
    browse_id: &str,
    page_type: Option<&str>,
    title: String,
    subtitle: String,
    thumbnail_url: Option<String>,
    filter: SearchFilter,
) -> Option<SearchResultItem> {
    let is_album = page_type == Some("MUSIC_PAGE_TYPE_ALBUM")
        || browse_id.starts_with("MPREb_")
        || browse_id.starts_with("OLAK");
    let is_artist = page_type == Some("MUSIC_PAGE_TYPE_ARTIST") || browse_id.starts_with("UC");
    let is_playlist = page_type == Some("MUSIC_PAGE_TYPE_PLAYLIST")
        || browse_id.starts_with("VL")
        || browse_id.starts_with("PL");

    if is_album && (filter == SearchFilter::All || filter == SearchFilter::Albums) {
        Some(SearchResultItem::Album(AlbumSummary {
            browse_id: browse_id.to_string(),
            title,
            artist: subtitle,
            year: None,
            thumbnail_url,
        }))
    } else if is_artist && (filter == SearchFilter::All || filter == SearchFilter::Artists) {
        Some(SearchResultItem::Artist(ArtistSummary {
            browse_id: browse_id.to_string(),
            name: title,
            subscribers: if subtitle.is_empty() {
                None
            } else {
                Some(subtitle)
            },
            thumbnail_url,
        }))
    } else if is_playlist && (filter == SearchFilter::All || filter == SearchFilter::Playlists) {
        Some(SearchResultItem::Playlist(PlaylistSummary {
            browse_id: browse_id.to_string(),
            title,
            subtitle,
            track_count: None,
            thumbnail_url,
            is_owned: false,
        }))
    } else {
        None
    }
}

pub fn parse_search_results(query: &str, filter: SearchFilter, root: &Value) -> SearchResults {
    let mut items = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    // 1. Parse Top Result (`musicCardShelfRenderer`) if present
    if let Some(card) = find_key_recursive(root, "musicCardShelfRenderer", 0)
        && let Some(top_item) = parse_card_shelf_top_result(card, filter)
    {
        let key = search_item_dedup_key(&top_item);
        if seen_ids.insert(key) {
            items.push(top_item);
        }
    }

    // 2. Parse all `musicResponsiveListItemRenderer` shelf rows
    let mut raw_renderers = Vec::new();
    collect_responsive_renderers(root, &mut raw_renderers);

    for item in raw_renderers {
        let browse_id = item
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .or_else(|| {
                item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/browseEndpoint/browseId")
            })
            .and_then(Value::as_str);
        let page_type = item
            .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            .or_else(|| {
                item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            })
            .and_then(Value::as_str);

        let flex_cols = item.get("flexColumns").and_then(Value::as_array);
        let title = flex_cols
            .and_then(|c| c.first())
            .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
            .and_then(extract_text);
        let subtitle = flex_cols
            .and_then(|c| c.get(1))
            .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
            .and_then(extract_text)
            .unwrap_or_default();

        // Check browse-based entities (Album / Artist / Playlist) BEFORE falling back to Song,
        // because albums & playlists may also carry an overlay play `videoId`.
        if let (Some(bid), Some(title_str)) = (browse_id, title.clone()) {
            let thumbnail_url = extract_best_thumbnail(item);
            if let Some(classified) =
                classify_browse_item(bid, page_type, title_str, subtitle, thumbnail_url, filter)
            {
                let key = search_item_dedup_key(&classified);
                if seen_ids.insert(key) {
                    items.push(classified);
                }
                continue;
            }
        }

        if matches!(filter, SearchFilter::All | SearchFilter::Songs)
            && let Some(track) = parse_responsive_track(item)
        {
            let song_item = SearchResultItem::Song(track);
            let key = search_item_dedup_key(&song_item);
            if seen_ids.insert(key) {
                items.push(song_item);
            }
        }
    }

    SearchResults {
        query: query.to_string(),
        filter,
        items,
    }
}

fn search_item_dedup_key(item: &SearchResultItem) -> String {
    match item {
        SearchResultItem::Song(t) => format!("song:{}", t.video_id),
        SearchResultItem::Album(a) => format!("album:{}", a.browse_id),
        SearchResultItem::Artist(a) => format!("artist:{}", a.browse_id),
        SearchResultItem::Playlist(p) => format!("playlist:{}", p.browse_id),
    }
}

fn collect_responsive_renderers<'a>(node: &'a Value, out: &mut Vec<&'a Value>) {
    match node {
        Value::Object(map) => {
            if let Some(item) = map.get("musicResponsiveListItemRenderer") {
                out.push(item);
                return;
            }
            for v in map.values() {
                collect_responsive_renderers(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_responsive_renderers(v, out);
            }
        }
        _ => {}
    }
}

/// Parses page 1 of the user's Library (Liked Songs + Playlists) and returns
/// `(LibraryData, next_liked_songs_continuation_token)`.
pub fn parse_library_first_page(
    liked_root: &Value,
    playlists_root: &Value,
) -> (LibraryData, Option<String>) {
    let mut liked_songs = Vec::new();
    // `VLLM` returns `musicPlaylistShelfRenderer`, while `FEmusic_liked_videos` returns
    // `musicShelfRenderer` (sometimes placing its continuation on the outer `sectionListRenderer`).
    // Accept either primary shelf (never requiring `setVideoId` for Liked Songs) and fall back
    // to scanning the full response root if the shelf itself lacks the continuation token.
    let next_liked_token = if let Some(shelf) =
        find_playlist_shelf(liked_root).or_else(|| find_album_shelf(liked_root))
    {
        if let Some(contents) = shelf.get("contents") {
            collect_tracks_recursive(contents, &mut liked_songs);
        }
        extract_continuation_token(shelf).or_else(|| extract_continuation_token(liked_root))
    } else {
        if let Some(secondary) =
            liked_root.pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents")
        {
            collect_tracks_recursive(secondary, &mut liked_songs);
        } else if let Some(single) =
            liked_root.pointer("/contents/singleColumnBrowseResultsRenderer")
        {
            collect_tracks_recursive(single, &mut liked_songs);
        }
        extract_continuation_token(liked_root)
    };

    let mut playlists = Vec::new();
    collect_playlists_recursive(playlists_root, &mut playlists);

    (
        LibraryData {
            liked_songs,
            playlists,
            subscriptions: Vec::new(),
        },
        next_liked_token,
    )
}

pub fn parse_library(liked_root: &Value, playlists_root: &Value) -> LibraryData {
    parse_library_first_page(liked_root, playlists_root).0
}

fn collect_playlists_recursive(node: &Value, out: &mut Vec<PlaylistSummary>) {
    match node {
        Value::Object(map) => {
            if let Some(item) = map.get("musicTwoRowItemRenderer")
                && let Some(browse_id) = item
                    .pointer("/navigationEndpoint/browseEndpoint/browseId")
                    .and_then(Value::as_str)
                && let Some(title) = item.get("title").and_then(extract_text)
            {
                let subtitle = item
                    .get("subtitle")
                    .and_then(extract_text)
                    .unwrap_or_default();
                let has_delete_menu = item
                    .pointer("/menu/menuRenderer/items")
                    .and_then(Value::as_array)
                    .is_some_and(|items| {
                        items.iter().any(|mi| {
                            mi.pointer("/menuNavigationItemRenderer/navigationEndpoint/confirmDialogEndpoint/content/confirmDialogRenderer/confirmButton/buttonRenderer/serviceEndpoint/deletePlaylistEndpoint").is_some()
                                || mi.pointer("/menuServiceItemRenderer/serviceEndpoint/deletePlaylistEndpoint").is_some()
                        })
                    });
                let is_user_playlist = browse_id != "VLLM"
                    && browse_id != "LM"
                    && !browse_id.starts_with("VLRD")
                    && !browse_id.starts_with("RD")
                    && !browse_id.starts_with("VLOLAK")
                    && (has_delete_menu
                        || browse_id.starts_with("VLPL")
                        || browse_id.starts_with("PL"));
                out.push(PlaylistSummary {
                    browse_id: browse_id.to_string(),
                    title,
                    subtitle,
                    track_count: None,
                    thumbnail_url: extract_best_thumbnail(item),
                    is_owned: is_user_playlist,
                });
                return;
            }
            for v in map.values() {
                collect_playlists_recursive(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_playlists_recursive(v, out);
            }
        }
        _ => {}
    }
}

pub fn extract_lyrics_browse_id(next_root: &Value) -> Option<String> {
    let tabs = next_root
        .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
        .and_then(Value::as_array)?;

    for tab in tabs {
        if let Some(browse_id) = tab
            .pointer("/tabRenderer/endpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
            && browse_id.starts_with("MPLYt")
        {
            return Some(browse_id.to_string());
        }
    }
    None
}

pub fn parse_lyrics(root: &Value) -> Option<Lyrics> {
    let section = root.pointer(
        "/contents/sectionListRenderer/contents/0/musicDescriptionShelfRenderer",
    )?;
    let body = section.get("description").and_then(extract_text)?;
    let source = section.get("footer").and_then(extract_text);
    let lines = body
        .lines()
        .map(|l| LyricLine {
            start_ms: None,
            text: l.to_string(),
        })
        .collect();

    Some(Lyrics {
        synced: false,
        source,
        lines,
    })
}

/// Parses standard LRC timestamped lyrics (`[mm:ss.xx] text` or `[mm:ss.xxx] text`)
/// returned by LRCLIB into sorted `Lyrics { synced: true, .. }`.
pub fn parse_lrc_lyrics(lrc: &str, source: Option<String>) -> Option<Lyrics> {
    let mut lines = Vec::new();
    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        if rest.is_empty() {
            continue;
        }
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close];
            if let Some(ms) = parse_lrc_timestamp_ms(tag) {
                timestamps.push(ms);
                rest = rest[close + 1..].trim_start();
            } else {
                // Metadata tag like [ar:...], [ti:...], [al:...] — skip whole line
                timestamps.clear();
                break;
            }
        }
        if timestamps.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        if text.is_empty() {
            continue;
        }
        for ms in timestamps {
            lines.push(LyricLine {
                start_ms: Some(ms),
                text: text.clone(),
            });
        }
    }

    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start_ms.unwrap_or(u64::MAX));
    Some(Lyrics {
        synced: true,
        source,
        lines,
    })
}

fn parse_lrc_timestamp_ms(tag: &str) -> Option<u64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: u64 = min_str.trim().parse().ok()?;
    let (secs_str, frac_str) = match sec_part.split_once('.') {
        Some((s, f)) => (s, Some(f)),
        None => (sec_part, None),
    };
    let secs: u64 = secs_str.trim().parse().ok()?;
    let millis: u64 = match frac_str {
        Some(f) if f.len() == 1 => f.parse::<u64>().ok()? * 100,
        Some(f) if f.len() == 2 => f.parse::<u64>().ok()? * 10,
        Some(f) if f.len() >= 3 => f[..3].parse::<u64>().ok()?,
        _ => 0,
    };
    Some(mins * 60_000 + secs * 1_000 + millis)
}

/// Extracts the authenticated user's real display name, `@handle`, and avatar thumbnail URL
/// from an InnerTube `account/account_menu` (or browse header) JSON response.
pub fn parse_account_profile(root: &Value) -> Option<AccountProfile> {
    let header = find_key_recursive(root, "activeAccountHeaderRenderer", 0)
        .or_else(|| find_key_recursive(root, "googleAccountHeaderRenderer", 0))?;

    let display_name = header
        .get("accountName")
        .or_else(|| header.get("name"))
        .and_then(extract_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;

    let handle = header
        .get("channelHandle")
        .or_else(|| header.get("email"))
        .and_then(extract_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != &display_name);

    let avatar_url = header
        .pointer("/accountPhoto/thumbnails")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .filter(|t| t.get("url").and_then(Value::as_str).is_some())
                .max_by_key(|t| t.get("width").and_then(Value::as_u64).unwrap_or(0))
                .or_else(|| arr.last())
                .and_then(|t| t.get("url"))
                .and_then(Value::as_str)
        })
        .and_then(normalize_thumbnail_url);

    Some(AccountProfile {
        display_name,
        handle,
        avatar_url,
    })
}

/// Detects YouTube Music / YouTube Premium membership signals from InnerTube `browse`
/// or `account/account_menu` responses.
pub fn detect_account_subscription(root: &Value) -> AccountSubscription {
    // 1. Check authoritative responseContext serviceTrackingParams first
    if let Some(services) = root
        .pointer("/responseContext/serviceTrackingParams")
        .and_then(Value::as_array)
    {
        for svc in services {
            if let Some(params) = svc.get("params").and_then(Value::as_array) {
                for param in params {
                    let key = param.get("key").and_then(Value::as_str).unwrap_or_default();
                    let val = param
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if matches!(key, "is_premium" | "ytm_premium" | "has_music_premium") {
                        if matches!(val, "1" | "true" | "TRUE") {
                            return AccountSubscription::Premium;
                        } else if matches!(val, "0" | "false" | "FALSE") {
                            return AccountSubscription::Free;
                        }
                    }
                }
            }
        }
    }

    // 2. Scan renderer markers (Premium logo/benefits vs Music Premium upgrade upsells)
    let mut saw_premium = false;
    let mut saw_free_upsell = false;
    scan_subscription_markers(root, &mut saw_premium, &mut saw_free_upsell, 0);

    if saw_premium {
        AccountSubscription::Premium
    } else if saw_free_upsell {
        AccountSubscription::Free
    } else {
        AccountSubscription::Unknown
    }
}

fn scan_subscription_markers(
    node: &Value,
    saw_premium: &mut bool,
    saw_free_upsell: &mut bool,
    depth: usize,
) {
    if depth > 24 || *saw_premium {
        return;
    }

    match node {
        Value::Object(map) => {
            // Promo / upsell containers are exclusively shown to non-Premium accounts;
            // record the free upsell signal and DO NOT recurse into their text fields.
            if map.contains_key("mealbarPromoRenderer")
                || map.contains_key("musicPromoRenderer")
                || map.contains_key("upsellDialogRenderer")
            {
                *saw_free_upsell = true;
                return;
            }

            if let Some(icon) = map.get("iconType").and_then(Value::as_str)
                && matches!(
                    icon,
                    "YOUTUBE_MUSIC_PREMIUM"
                        | "MUSIC_PREMIUM"
                        | "YTM_PREMIUM"
                        | "BADGE_STYLE_TYPE_PREMIUM"
                        | "PREMIUM"
                        | "PAID_MEMBERSHIPS"
                )
            {
                *saw_premium = true;
                return;
            }

            if let Some(url) = map.get("url").and_then(Value::as_str) {
                let lower = url.to_lowercase();
                if lower.contains("premium_upsell") {
                    *saw_free_upsell = true;
                }
            }

            if let Some(s) = map
                .get("simpleText")
                .or_else(|| map.get("text"))
                .or_else(|| map.get("tooltip"))
                .or_else(|| map.get("label"))
                .and_then(Value::as_str)
            {
                let lower = s.to_lowercase();
                let is_upsell_phrase = lower.contains("get ")
                    || lower.contains("try ")
                    || lower.contains("upgrade")
                    || lower.contains("free trial")
                    || lower.contains("subscribe")
                    || lower.contains("geç")
                    || lower.contains("dene")
                    || lower.contains("ücretsiz")
                    || lower.contains("abone ol")
                    || lower.contains("satın al")
                    || lower.contains("を利用");

                if is_upsell_phrase
                    && (lower.contains("premium") || lower == "upgrade")
                {
                    *saw_free_upsell = true;
                    return;
                }

                // Match multilingual owned-Premium membership & benefits labels
                // (never inside promo containers or upsell phrases).
                if !is_upsell_phrase
                    && (lower.contains("paid memberships")
                        || lower.contains("ücretli üyelikler")
                        || lower.contains("purchases and memberships")
                        || lower.contains("satın alınanlar ve üyelikler")
                        || lower.contains("購入とメンバーシップ")
                        || lower.contains("your premium benefits")
                        || lower.contains("your music premium benefits")
                        || lower.contains("premium avantajlar")
                        || lower.contains("premium 特典")
                        || lower == "youtube music premium"
                        || lower == "youtube premium")
                {
                    *saw_premium = true;
                    return;
                }
            }

            for v in map.values() {
                scan_subscription_markers(v, saw_premium, saw_free_upsell, depth + 1);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                scan_subscription_markers(v, saw_premium, saw_free_upsell, depth + 1);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_premium_from_service_tracking_params() {
        let premium_resp = json!({
            "responseContext": {
                "serviceTrackingParams": [{
                    "service": "GFEEDBACK",
                    "params": [
                        { "key": "logged_in", "value": "1" },
                        { "key": "is_premium", "value": "1" }
                    ]
                }]
            }
        });
        assert_eq!(
            detect_account_subscription(&premium_resp),
            AccountSubscription::Premium
        );

        let free_resp = json!({
            "responseContext": {
                "serviceTrackingParams": [{
                    "service": "GFEEDBACK",
                    "params": [
                        { "key": "logged_in", "value": "1" },
                        { "key": "is_premium", "value": "0" }
                    ]
                }]
            }
        });
        assert_eq!(
            detect_account_subscription(&free_resp),
            AccountSubscription::Free
        );
    }

    #[test]
    fn detects_free_account_from_upgrade_upsell() {
        let menu = json!({
            "actions": [{
                "openPopupAction": {
                    "popup": {
                        "multiPageMenuRenderer": {
                            "sections": [{
                                "multiPageMenuSectionRenderer": {
                                    "items": [{
                                        "compactLinkRenderer": {
                                            "title": { "runs": [{ "text": "Get Music Premium" }] },
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "SPunlimited" }
                                            }
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }]
        });
        assert_eq!(
            detect_account_subscription(&menu),
            AccountSubscription::Free
        );
    }

    #[test]
    fn detects_premium_from_logo_icon_type() {
        let home = json!({
            "header": {
                "musicLogoRenderer": {
                    "icon": { "iconType": "YOUTUBE_MUSIC_PREMIUM" }
                }
            }
        });
        assert_eq!(
            detect_account_subscription(&home),
            AccountSubscription::Premium
        );

        let tr_account_menu = json!({
            "actions": [{
                "openPopupAction": {
                    "popup": {
                        "multiPageMenuRenderer": {
                            "sections": [{
                                "multiPageMenuSectionRenderer": {
                                    "items": [{
                                        "compactLinkRenderer": {
                                            "icon": { "iconType": "MONETIZATION_ON" },
                                            "title": { "runs": [{ "text": "Ücretli üyelikler" }] },
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "SPunlimited" }
                                            }
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }]
        });
        assert_eq!(
            detect_account_subscription(&tr_account_menu),
            AccountSubscription::Premium
        );

        let en_account_menu = json!({
            "actions": [{
                "openPopupAction": {
                    "popup": {
                        "multiPageMenuRenderer": {
                            "sections": [{
                                "multiPageMenuSectionRenderer": {
                                    "items": [{
                                        "compactLinkRenderer": {
                                            "icon": { "iconType": "PREMIUM" },
                                            "title": { "runs": [{ "text": "Paid memberships" }] },
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "SPunlimited" }
                                            }
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }]
        });
        assert_eq!(
            detect_account_subscription(&en_account_menu),
            AccountSubscription::Premium
        );
    }

    #[test]
    fn promo_banner_mentioning_youtube_music_premium_is_free_not_premium() {
        let free_promo_en = json!({
            "frameworkUpdates": {},
            "promo": {
                "mealbarPromoRenderer": {
                    "messageTexts": [{
                        "runs": [{ "text": "Enjoy ad-free music with YouTube Music Premium" }]
                    }]
                }
            }
        });
        assert_eq!(
            detect_account_subscription(&free_promo_en),
            AccountSubscription::Free
        );

        let free_promo_tr = json!({
            "contents": {
                "text": "Reklamsız müzik için YouTube Music Premium'u deneyin",
                "navigationEndpoint": {
                    "browseEndpoint": { "browseId": "SPunlimited" }
                }
            }
        });
        assert_eq!(
            detect_account_subscription(&free_promo_tr),
            AccountSubscription::Free
        );
    }

    #[test]
    fn parses_two_column_playlist_detail_with_tracks() {
        let mock = json!({
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicResponsiveHeaderRenderer": {
                                            "title": { "runs": [{ "text": "Late Night Anime Mix" }] },
                                            "subtitle": { "runs": [{ "text": "Playlist • 2026" }] },
                                            "secondSubtitle": { "runs": [{ "text": "12 songs" }] }
                                        }
                                    }]
                                }
                            }
                        }
                    }],
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicPlaylistShelfRenderer": {
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": { "videoId": "abc123XYZ99" },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Nightcall" }] } } },
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Kavinsky" }] } } }
                                            ],
                                            "fixedColumns": [
                                                { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [{ "text": "4:18" }] } } }
                                            ]
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }
        });

        let detail = parse_collection_detail("VLPLtest123", &mock);
        assert_eq!(detail.title, "Late Night Anime Mix");
        assert_eq!(detail.tracks.len(), 1);
        assert_eq!(detail.tracks[0].video_id, "abc123XYZ99");
        assert_eq!(detail.tracks[0].title, "Nightcall");
        assert_eq!(detail.tracks[0].artists_display(), "Kavinsky");
        assert_eq!(detail.tracks[0].duration_secs, Some(258));
        assert_eq!(
            detail.tracks[0].thumbnail_url.as_deref(),
            Some("https://i.ytimg.com/vi/abc123XYZ99/hqdefault.jpg")
        );
    }

    #[test]
    fn normalizes_protocol_relative_and_upgrades_google_artwork_size() {
        assert_eq!(
            normalize_thumbnail_url(
                "//lh3.googleusercontent.com/abc123XYZ=w60-h60-l90-rj"
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/abc123XYZ=w544-h544-l90-rj")
        );
        assert_eq!(
            normalize_thumbnail_url("https://lh3.googleusercontent.com/abc123XYZ").as_deref(),
            Some("https://lh3.googleusercontent.com/abc123XYZ=w544-h544-l90-rj")
        );
        // Preserves already high-res Google artwork URLs
        assert_eq!(
            normalize_thumbnail_url(
                "https://lh3.googleusercontent.com/abc123XYZ=w544-h544-l90-rj"
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/abc123XYZ=w544-h544-l90-rj")
        );
    }

    #[test]
    fn extracts_best_thumbnail_from_video_details_and_thumbnail_renderer() {
        let player_like = json!({
            "videoDetails": {
                "thumbnail": {
                    "thumbnails": [
                        { "url": "//i.ytimg.com/vi/EJRnE1M97wk/default.jpg", "width": 120, "height": 90 },
                        { "url": "//i.ytimg.com/vi/EJRnE1M97wk/hqdefault.jpg", "width": 480, "height": 360 }
                    ]
                }
            }
        });
        assert_eq!(
            extract_best_thumbnail(&player_like).as_deref(),
            Some("https://i.ytimg.com/vi/EJRnE1M97wk/hqdefault.jpg")
        );

        let renderer_like = json!({
            "thumbnailRenderer": {
                "musicThumbnailRenderer": {
                    "thumbnail": {
                        "thumbnails": [
                            { "url": "https://lh3.googleusercontent.com/cover1=w60-h60-l90-rj", "width": 60, "height": 60 },
                            { "url": "https://lh3.googleusercontent.com/cover1=w226-h226-l90-rj", "width": 226, "height": 226 }
                        ]
                    }
                }
            }
        });
        assert_eq!(
            extract_best_thumbnail(&renderer_like).as_deref(),
            Some("https://lh3.googleusercontent.com/cover1=w226-h226-l90-rj")
        );
    }

    #[test]
    fn parses_home_and_explore_two_row_and_grid_renderers_with_upgraded_covers() {
        let browse = json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {
                                                    "musicCarouselShelfBasicHeaderRenderer": {
                                                        "title": { "runs": [{ "text": "Quick picks" }] }
                                                    }
                                                },
                                                "contents": [{
                                                    "musicTwoRowItemRenderer": {
                                                        "title": { "runs": [{ "text": "Idol" }] },
                                                        "subtitle": { "runs": [{ "text": "YOASOBI" }] },
                                                        "navigationEndpoint": {
                                                            "watchEndpoint": { "videoId": "ZRtdQ81jPUQ" }
                                                        },
                                                        "thumbnailRenderer": {
                                                            "musicThumbnailRenderer": {
                                                                "thumbnail": {
                                                                    "thumbnails": [
                                                                        { "url": "https://yt3.googleusercontent.com/idol123=w120-h120-l90-rj", "width": 120, "height": 120 }
                                                                    ]
                                                                }
                                                            }
                                                        }
                                                    }
                                                }]
                                            }
                                        },
                                        {
                                            "musicGridRenderer": {
                                                "header": {
                                                    "gridHeaderRenderer": {
                                                        "title": { "runs": [{ "text": "Explore Grid" }] }
                                                    }
                                                },
                                                "items": [{
                                                    "musicTwoRowItemRenderer": {
                                                        "title": { "runs": [{ "text": "No Thumb Track" }] },
                                                        "subtitle": { "runs": [{ "text": "Artist" }] },
                                                        "overlay": {
                                                            "musicItemThumbnailOverlayRenderer": {
                                                                "content": {
                                                                    "musicPlayButtonRenderer": {
                                                                        "playNavigationEndpoint": {
                                                                            "watchEndpoint": { "videoId": "EJRnE1M97wk" }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let feed = parse_home_feed(&browse);
        assert_eq!(feed.sections.len(), 2);
        assert_eq!(
            feed.sections[0].tracks[0].thumbnail_url.as_deref(),
            Some("https://yt3.googleusercontent.com/idol123=w544-h544-l90-rj")
        );
        assert_eq!(
            feed.sections[1].tracks[0].thumbnail_url.as_deref(),
            Some("https://i.ytimg.com/vi/EJRnE1M97wk/hqdefault.jpg")
        );
    }

    #[test]
    fn extracts_continuation_tokens_across_all_innertube_formats() {
        let next_cont = json!({
            "continuations": [{
                "nextContinuationData": { "continuation": "4qmFsgI_PAGE_2" }
            }]
        });
        assert_eq!(
            extract_continuation_token(&next_cont).as_deref(),
            Some("4qmFsgI_PAGE_2")
        );

        let radio_cont = json!({
            "continuations": [{
                "nextRadioContinuationData": { "continuation": "RADIO_CONT_TOKEN" }
            }]
        });
        assert_eq!(
            extract_continuation_token(&radio_cont).as_deref(),
            Some("RADIO_CONT_TOKEN")
        );

        let item_renderer = json!({
            "contents": [{
                "continuationItemRenderer": {
                    "continuationEndpoint": {
                        "continuationCommand": { "token": "CMD_TOKEN_PAGE_3" }
                    }
                }
            }]
        });
        assert_eq!(
            extract_continuation_token(&item_renderer).as_deref(),
            Some("CMD_TOKEN_PAGE_3")
        );
    }

    #[test]
    fn parses_playlist_shelf_and_append_action_continuation_pages() {
        let shelf_cont = json!({
            "continuationContents": {
                "musicPlaylistShelfContinuation": {
                    "contents": [{
                        "musicResponsiveListItemRenderer": {
                            "playlistItemData": { "videoId": "EJRnE1M97wk" },
                            "flexColumns": [
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track 101" }] } } },
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist A" }] } } }
                            ]
                        }
                    }],
                    "continuations": [{
                        "nextContinuationData": { "continuation": "TOKEN_PAGE_3" }
                    }]
                }
            }
        });
        let (tracks1, tok1) = parse_continuation_tracks(&shelf_cont);
        assert_eq!(tracks1.len(), 1);
        assert_eq!(tracks1[0].video_id, "EJRnE1M97wk");
        assert_eq!(tok1.as_deref(), Some("TOKEN_PAGE_3"));

        let append_action = json!({
            "onResponseReceivedActions": [{
                "appendContinuationItemsAction": {
                    "continuationItems": [
                        {
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": { "videoId": "ZRtdQ81jPUQ" },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track 201" }] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist B" }] } } }
                                ]
                            }
                        },
                        {
                            "continuationItemRenderer": {
                                "continuationEndpoint": {
                                    "continuationCommand": { "token": "TOKEN_PAGE_4" }
                                }
                            }
                        }
                    ]
                }
            }]
        });
        let (tracks2, tok2) = parse_continuation_tracks(&append_action);
        assert_eq!(tracks2.len(), 1);
        assert_eq!(tracks2[0].video_id, "ZRtdQ81jPUQ");
        assert_eq!(tok2.as_deref(), Some("TOKEN_PAGE_4"));
    }

    #[test]
    fn filters_turkish_media_labels_extracts_duration_and_set_video_id() {
        let two_row = json!({
            "title": { "runs": [{ "text": "Bling-Bang-Bang-Born" }] },
            "subtitle": { "runs": [{ "text": "Şarkı • Creepy Nuts • 2:49" }] },
            "navigationEndpoint": { "watchEndpoint": { "videoId": "mLW35YMzELE" } }
        });
        let track = parse_two_row_track(&two_row).expect("parse two-row");
        assert_eq!(track.artists_display(), "Creepy Nuts");
        assert_eq!(track.duration_secs, Some(169));
        assert_eq!(track.duration_formatted(), "2:49");

        let responsive = json!({
            "playlistItemData": {
                "videoId": "EJRnE1M97wk",
                "playlistSetVideoId": "SET_VID_001"
            },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Şarkı • Artist X" }] } } }
            ]
        });
        let resp_track = parse_responsive_track(&responsive).expect("parse responsive");
        assert_eq!(resp_track.artists_display(), "Artist X");
        assert_eq!(resp_track.set_video_id.as_deref(), Some("SET_VID_001"));
        // Missing duration formats as empty string, never "0:00"
        assert_eq!(resp_track.duration_formatted(), "");
    }

    #[test]
    fn ignores_suggested_songs_shelf_in_empty_and_owned_playlists() {
        let empty_owned_playlist = json!({
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicEditablePlaylistDetailHeaderRenderer": {
                                            "header": {
                                                "musicResponsiveHeaderRenderer": {
                                                    "title": { "runs": [{ "text": "Boş Listem" }] }
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }
                    }],
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [
                                {
                                    "musicPlaylistShelfRenderer": {
                                        "contents": []
                                    }
                                },
                                {
                                    "musicShelfRenderer": {
                                        "title": { "runs": [{ "text": "Önerilen parçalar" }] },
                                        "contents": [{
                                            "musicResponsiveListItemRenderer": {
                                                "playlistItemData": { "videoId": "EJRnE1M97wk" },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Suggested Song" }] } } },
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Some Artist" }] } } }
                                                ]
                                            }
                                        }],
                                        "continuations": [{
                                            "nextContinuationData": { "continuation": "SUGGESTION_CONT_SHOULD_BE_IGNORED" }
                                        }]
                                    }
                                },
                                {
                                    "musicCarouselShelfRenderer": {
                                        "contents": [{
                                            "musicTwoRowItemRenderer": {
                                                "title": { "runs": [{ "text": "Related Track" }] },
                                                "navigationEndpoint": { "watchEndpoint": { "videoId": "ZRtdQ81jPUQ" } }
                                            }
                                        }]
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        });

        let (detail, next_tok) = parse_collection_detail_page("VLPLempty123", &empty_owned_playlist);
        assert_eq!(detail.title, "Boş Listem");
        assert!(detail.is_editable);
        assert!(detail.tracks.is_empty(), "Suggested tracks must not appear in empty playlist");
        assert!(next_tok.is_none(), "Suggestion shelf continuation must be ignored");

        // Owned playlist with 1 genuine track (with setVideoId) + 1 suggestion (no setVideoId)
        let owned_with_real_and_suggestion = json!({
            "header": {
                "musicEditablePlaylistDetailHeaderRenderer": {
                    "header": {
                        "musicDetailHeaderRenderer": {
                            "title": { "runs": [{ "text": "Favorilerim" }] }
                        }
                    }
                }
            },
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicPlaylistShelfRenderer": {
                                    "contents": [
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "playlistItemData": {
                                                    "videoId": "EJRnE1M97wk",
                                                    "playlistSetVideoId": "REAL_SET_ID_1"
                                                },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Real Track" }] } } },
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Real Artist" }] } } }
                                                ]
                                            }
                                        },
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "playlistItemData": { "videoId": "ZRtdQ81jPUQ" },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Inline Suggestion" }] } } },
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Suggested Artist" }] } } }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }]
                        }
                    }
                }
            }
        });

        let (detail2, _) =
            parse_collection_detail_page("VLPLowned999", &owned_with_real_and_suggestion);
        assert_eq!(detail2.tracks.len(), 1);
        assert_eq!(detail2.tracks[0].video_id, "EJRnE1M97wk");
        assert_eq!(detail2.tracks[0].set_video_id.as_deref(), Some("REAL_SET_ID_1"));
    }

    #[test]
    fn parses_liked_videos_music_shelf_without_set_video_id() {
        let liked_resp = json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "playlistItemData": { "videoId": "EJRnE1M97wk" },
                                                    "flexColumns": [
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Liked Track 1" }] } } },
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist A • 3:21" }] } } }
                                                    ]
                                                }
                                            }],
                                            "continuations": [{
                                                "nextContinuationData": { "continuation": "LIKED_PAGE_2" }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });
        let (lib, next_tok) = parse_library_first_page(&liked_resp, &json!({}));
        assert_eq!(lib.liked_songs.len(), 1);
        assert_eq!(lib.liked_songs[0].video_id, "EJRnE1M97wk");
        assert_eq!(lib.liked_songs[0].title, "Liked Track 1");
        assert_eq!(next_tok.as_deref(), Some("LIKED_PAGE_2"));
    }

    #[test]
    fn parses_account_profile_and_lrc_synced_lyrics() {
        let menu = json!({
            "actions": [{
                "openPopupAction": {
                    "popup": {
                        "multiPageMenuRenderer": {
                            "header": {
                                "activeAccountHeaderRenderer": {
                                    "accountName": { "runs": [{ "text": "Egehan Şımarık" }] },
                                    "channelHandle": { "runs": [{ "text": "@egehan" }] },
                                    "accountPhoto": {
                                        "thumbnails": [
                                            { "url": "https://yt3.ggpht.com/avatar123=s88-c-k-c0x00ffffff-no-rj", "width": 88, "height": 88 }
                                        ]
                                    }
                                }
                            }
                        }
                    }
                }
            }]
        });
        let profile = parse_account_profile(&menu).expect("parse account profile");
        assert_eq!(profile.display_name, "Egehan Şımarık");
        assert_eq!(profile.handle.as_deref(), Some("@egehan"));
        assert!(profile
            .avatar_url
            .as_deref()
            .is_some_and(|u| u.starts_with("https://yt3.ggpht.com/avatar123")));

        let lrc = "[ti:Idol]\n[00:12.34] Muteki no egao de arasu media\n[00:16.500] Shiritai sono himitsu misuteriasu\n";
        let synced = parse_lrc_lyrics(lrc, Some("LRCLIB".into())).expect("parse lrc");
        assert!(synced.synced);
        assert_eq!(synced.lines.len(), 2);
        assert_eq!(synced.lines[0].start_ms, Some(12_340));
        assert_eq!(synced.lines[1].start_ms, Some(16_500));
    }

    #[test]
    fn extracts_search_chips_top_result_and_artist_detail_page() {
        let search_resp = json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "header": {
                                        "chipCloudRenderer": {
                                            "chips": [
                                                {
                                                    "chipCloudChipRenderer": {
                                                        "text": { "runs": [{ "text": "Şarkılar" }] },
                                                        "navigationEndpoint": { "searchEndpoint": { "params": "EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D" } }
                                                    }
                                                },
                                                {
                                                    "chipCloudChipRenderer": {
                                                        "text": { "runs": [{ "text": "Albümler" }] },
                                                        "navigationEndpoint": { "searchEndpoint": { "params": "EgWKAQIYAWoKEAMQBBAJEAoQBQ%3D%3D" } }
                                                    }
                                                },
                                                {
                                                    "chipCloudChipRenderer": {
                                                        "text": { "runs": [{ "text": "Sanatçılar" }] },
                                                        "navigationEndpoint": { "searchEndpoint": { "params": "EgWKAQIgAWoKEAMQBBAJEAoQBQ%3D%3D" } }
                                                    }
                                                },
                                                {
                                                    "chipCloudChipRenderer": {
                                                        "text": { "runs": [{ "text": "Topluluk çalma listeleri" }] },
                                                        "navigationEndpoint": { "searchEndpoint": { "params": "EgeKAQQoADgBagwQDhAKEAMQBBAJEAU%3D" } }
                                                    }
                                                }
                                            ]
                                        }
                                    },
                                    "contents": [
                                        {
                                            "musicCardShelfRenderer": {
                                                "title": { "runs": [{ "text": "YOASOBI" }] },
                                                "subtitle": { "runs": [{ "text": "Sanatçı • 6,2 Mn abone" }] },
                                                "onTap": { "browseEndpoint": { "browseId": "UCvpredjG93ifbCP1Y77JyFA" } }
                                            }
                                        },
                                        {
                                            "musicShelfRenderer": {
                                                "contents": [{
                                                    "musicResponsiveListItemRenderer": {
                                                        "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_1234567" } },
                                                        "flexColumns": [
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "THE BOOK" }] } } },
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Albüm • YOASOBI • 2021" }] } } }
                                                        ]
                                                    }
                                                }]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let chips = extract_search_chip_params(&search_resp);
        assert_eq!(chips.len(), 4);
        assert_eq!(
            chips.get(&SearchFilter::Playlists).map(String::as_str),
            Some("EgeKAQQoADgBagwQDhAKEAMQBBAJEAU%3D")
        );

        let all_res = parse_search_results("YOASOBI", SearchFilter::All, &search_resp);
        assert_eq!(all_res.items.len(), 2);
        assert!(matches!(&all_res.items[0], SearchResultItem::Artist(a) if a.browse_id == "UCvpredjG93ifbCP1Y77JyFA"));
        assert!(matches!(&all_res.items[1], SearchResultItem::Album(a) if a.browse_id == "MPREb_1234567"));

        let artist_page = json!({
            "header": {
                "musicImmersiveHeaderRenderer": {
                    "title": { "runs": [{ "text": "YOASOBI" }] },
                    "monthlyListenerCount": { "runs": [{ "text": "14,2 Mn aylık dinleyici" }] }
                }
            },
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {
                                            "musicShelfRenderer": {
                                                "contents": [{
                                                    "musicResponsiveListItemRenderer": {
                                                        "playlistItemData": { "videoId": "ZRtdQ81jPUQ" },
                                                        "flexColumns": [
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Idol" }] } } },
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "YOASOBI" }] } } }
                                                        ]
                                                    }
                                                }]
                                            }
                                        },
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "contents": [{
                                                    "musicTwoRowItemRenderer": {
                                                        "title": { "runs": [{ "text": "THE BOOK 3" }] },
                                                        "subtitle": { "runs": [{ "text": "Albüm • 2023" }] },
                                                        "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_book3" } }
                                                    }
                                                }]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let (detail, _) = parse_collection_detail_page("UCvpredjG93ifbCP1Y77JyFA", &artist_page);
        assert_eq!(detail.title, "YOASOBI");
        assert_eq!(detail.tracks.len(), 1);
        assert_eq!(detail.tracks[0].title, "Idol");
        assert_eq!(detail.related_albums.len(), 1);
        assert_eq!(detail.related_albums[0].browse_id, "MPREb_book3");
    }
}
