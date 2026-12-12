//! VK Audio API: поиск треков, музыка пользователя, проверка токена.
//! Повторяет вызовы Python-библиотеки vkpymusic (VkMobileClient-параметры).

use serde_json::{Map, Value};
use std::collections::HashSet;

const BASE: &str = "https://api.vk.com/method/";
const V: &str = "5.131";

#[derive(Clone, Debug)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub url: String,
    pub duration: u64,
    /// URL обложки трека (пустая строка, если недоступна).
    pub cover: String,
    /// Владелец трека (VK `owner_id`), нужен для лайков/сохранения.
    pub owner_id: i64,
    /// ID аудиозаписи (VK `id`), нужен для лайков/сохранения.
    pub audio_id: i64,
    /// Жанр трека (VK `genre_id`), нужен для фильтрации по жанру.
    pub genre: i64,
}

/// Ошибка VK API, чтобы вернуть понятный ответ модели.
#[derive(Debug)]
pub struct VkError(pub String);

impl std::fmt::Display for VkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

fn query(params: &[(&str, String)]) -> String {
    let mut parts = vec![
        "https=1".to_string(),
        "lang=ru".to_string(),
        "extended=1".to_string(),
    ];
    parts.extend(
        params
            .iter()
            .map(|(k, v)| format!("{}={}", k, urlencode(v))),
    );
    parts.push(format!("v={}", V));
    parts.join("&")
}

pub(crate) fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Выполнить GET-запрос к методу VK через curl_chrome110 и вернуть тело `response`.
/// Используем бандл-бинарь с отпечатком Chrome 110, как в TokenReceiver
/// (curl_cffi impersonate="chrome110"): иначе VK отвечает «неподдерживаемое
/// приложение».
fn api_get(token: &str, method: &str, params: &[(&str, String)]) -> Result<Value, VkError> {
    let mut q = query(params);
    q.push_str(&format!("&access_token={}", urlencode(token)));
    let url = format!("{}{}?{}", BASE, method, q);

    let body = crate::curl::get_text(&url).map_err(VkError)?;
    let data: Value = serde_json::from_str(&body).map_err(|e| VkError(format!("JSON: {e}")))?;

    if let Some(err) = data.get("error") {
        let code = err
            .get("error_code")
            .and_then(Value::as_i64)
            .map(|c| c.to_string())
            .unwrap_or_else(|| "?".into());
        let msg = err
            .get("error_msg")
            .and_then(Value::as_str)
            .unwrap_or("неизвестно");
        return Err(VkError(format!("VK ошибка {}: {}", code, msg)));
    }
    Ok(data.get("response").cloned().unwrap_or(Value::Null))
}

/// Достать массив треков из ответа метода, который кладёт их в `response.items`
/// (как `audio.search`, `audio.get`), и преобразовать в `Vec<Track>`.
fn items_from(resp: &Value) -> Vec<Track> {
    resp.get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(track_from)
        .collect()
}

/// Поиск треков по тексту запроса.
pub fn search(token: &str, query: &str, count: u32) -> Result<Vec<Track>, VkError> {
    let resp = api_get(
        token,
        "audio.search",
        &[
            ("q", query.to_string()),
            ("count", count.to_string()),
            ("offset", "0".into()),
            ("sort", "0".into()),
            ("autocomplete", "1".into()),
        ],
    )?;
    Ok(items_from(&resp))
}

/// Сопоставить текстовый запрос жанра с `genre_id` VK.
///
/// ВАЖНО: у VK две разные схемы идентификаторов жанра.
///  - В поле `genre_id` ОБЪЕКТА трека (в выдаче `audio.search`, `audio.get`)
///    жанры пронумерованы 1..22 (джаз/блюз = 17, классика = 21 и т.д.).
///  - В параметре `genre_id` метода `audio.getPopular` используется отдельный
///    список 1000+ (джаз = 1001).
/// Эта функция возвращает id из первой (объектной) схемы — именно по нему мы
/// фильтруем результаты обычного поиска. Для `audio.getPopular` id не подходит.
pub fn genre_id(query: &str) -> Option<i64> {
    let q = query.trim().to_lowercase();
    let map: &[(&str, i64)] = &[
        ("рок", 1),
        ("rock", 1),
        ("рок-н-ролл", 1),
        ("рок-н-рол", 1),
        ("рокнролл", 1),
        ("рок-н-рольный", 1),
        ("rock-n-roll", 1),
        ("rock and roll", 1),
        ("rock'n'roll", 1),
        ("поп", 2),
        ("pop", 2),
        ("эстрада", 2),
        ("рэп", 3),
        ("реп", 3),
        ("хип-хоп", 3),
        ("хип хоп", 3),
        ("hip-hop", 3),
        ("hip hop", 3),
        ("rap", 3),
        ("лаунж", 4),
        ("lounge", 4),
        ("easy listening", 4),
        ("хаус", 5),
        ("house", 5),
        ("клубная", 5),
        ("танцевальная", 5),
        ("dance", 5),
        ("инструментал", 6),
        ("instrumental", 6),
        ("метал", 7),
        ("металл", 7),
        ("metal", 7),
        ("дабстеп", 8),
        ("dubstep", 8),
        ("драм-н-бейс", 9),
        ("drum and bass", 9),
        ("dnb", 9),
        ("транс", 10),
        ("trance", 10),
        ("техно", 11),
        ("techno", 11),
        ("электро", 12),
        ("electro", 12),
        ("электронная", 12),
        ("инди", 13),
        ("indie", 13),
        ("альтернатива", 14),
        ("alternative", 14),
        ("панк", 15),
        ("punk", 15),
        ("фолк", 16),
        ("folk", 16),
        ("джаз", 17),
        ("jazz", 17),
        ("блюз", 17),
        ("blues", 17),
        ("латина", 18),
        ("latin", 18),
        ("латино", 18),
        ("регги", 19),
        ("reggae", 19),
        ("этно", 20),
        ("world", 20),
        ("классика", 21),
        ("классическая", 21),
        ("classical", 21),
        ("саундтрек", 22),
        ("soundtrack", 22),
    ];
    map.iter().find(|(name, _)| *name == q).map(|(_, id)| *id)
}

/// Популярные треки по жанру через `audio.getPopular`.
///
/// Формат ответа `audio.getPopular` нестабилен: он может вернуть объект
/// `{count, items}` (как `audio.search`) либо плоский массив треков с
/// `next_from` в конце. Распознаём оба варианта. Метод доступен не для всех
/// токенов — может вернуть пусто, тогда вызывающий использует фолбэк-поиск.
pub fn popular_by_genre(token: &str, genre: i64, count: u32) -> Result<Vec<Track>, VkError> {
    // В `audio.getPopular` жанр передаётся по отдельной схеме 1000+.
    // Пробуем параметр как есть; если не сработает — вернёмся к фолбэку.
    let resp = api_get(
        token,
        "audio.getPopular",
        &[
            ("genre_id", genre.to_string()),
            ("count", count.to_string()),
            ("offset", "0".into()),
            ("only_eng", "0".into()),
        ],
    )?;
    let tracks = match &resp {
        Value::Object(_) => items_from(&resp),
        Value::Array(a) => a
            .iter()
            .filter(|v| v.is_object())
            .cloned()
            .filter_map(|v| track_from(&v))
            .collect(),
        _ => Vec::new(),
    };
    Ok(tracks)
}

/// Собрать очередь треков для запроса жанра («включи джаз»).
///
/// Берём «настоящий» жанровый раздел через `audio.getPopular`. Пустой список —
/// это корректный результат (жанр ничего не вернул), без фолбэка на текстовый
/// поиск: он подхватывает случайные треки, просто содержащие слово запроса.
pub fn genre_tracks(token: &str, query: &str, count: u32, limit: usize) -> Result<Vec<Track>, VkError> {
    let Some(genre) = genre_id(query) else {
        return Ok(Vec::new());
    };

    let popular = popular_by_genre(token, genre, count)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for t in popular {
        if seen.insert(t.id.clone()) {
            out.push(t);
            if out.len() >= limit {
                break;
            }
        }
    }
    Ok(out)
}

/// Треки пользователя по его числовому id.
pub fn user_music(token: &str, user_id: &str, count: u32) -> Result<Vec<Track>, VkError> {
    let resp = api_get(
        token,
        "audio.get",
        &[
            ("owner_id", user_id.to_string()),
            ("count", count.to_string()),
            ("offset", "0".into()),
        ],
    )?;
    Ok(items_from(&resp))
}

/// Понравившиеся треки текущего пользователя («Мои аудиозаписи»).
/// `audio.get` без `owner_id` возвращает треки авторизованного пользователя —
/// это те, что добавлены в «Мою музыку» через `audio.add` (т.е. лайкнутые).
pub fn liked_music(token: &str, count: u32) -> Result<Vec<Track>, VkError> {
    let resp = api_get(
        token,
        "audio.get",
        &[
            ("count", count.to_string()),
            ("offset", "0".into()),
        ],
    )?;
    Ok(items_from(&resp))
}

/// Проверить, лайкнут ли трек, по его исходным `owner_id`+`audio_id`.
///
/// В отличие от сверки с «Моими аудиозаписями», `likes.isLiked` проверяет
/// именно исходную запись трека из поиска. Это надёжно, потому что при
/// добавлении в библиотеку VK выдаёт треку другой идентификатор, и сверка по
/// `audio_id` не находила бы совпадение.
pub fn is_liked(token: &str, track: &Track) -> Result<bool, VkError> {
    if track.owner_id == 0 || track.audio_id == 0 {
        return Ok(false);
    }
    let resp = api_get(
        token,
        "likes.isLiked",
        &[
            ("type", "audio".to_string()),
            ("owner_id", track.owner_id.to_string()),
            ("item_id", track.audio_id.to_string()),
        ],
    )?;
    Ok(resp
        .get("liked")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        != 0)
}

/// Проверка токена: имя и фамилия профиля.
pub fn check_token(token: &str) -> Result<String, VkError> {
    let resp = api_get(token, "account.getProfileInfo", &[])?;
    let first = resp.get("first_name").and_then(Value::as_str).unwrap_or("");
    let last = resp.get("last_name").and_then(Value::as_str).unwrap_or("");
    let name = format!("{} {}", first, last).trim().to_string();
    Ok(if name.is_empty() {
        "токен действителен".into()
    } else {
        name
    })
}

fn track_from(v: &Value) -> Option<Track> {
    let title = v
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let artist = v
        .get("artist")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let url = v
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if title.is_empty() || url.is_empty() {
        return None;
    }
    // Извлекаем реальный VK-идентификатор трека (если есть): owner_id и id.
    let owner_id = v.get("owner_id").and_then(Value::as_i64).unwrap_or(0);
    let audio_id = v.get("id").and_then(Value::as_i64).unwrap_or(0);
    // Если числового id нет, генерируем стабильный ключ из title+artist.
    let id = if audio_id != 0 {
        audio_id.to_string()
    } else {
        format!("{}|{}", artist, title)
    };
    // Обложка трека: VK отдаёт её в альбоме (`album.thumb.photo_...`) либо в
    // списке `track_covers`. Забираем наибольшую доступную версию.
    let cover = v
        .get("album")
        .and_then(|a| a.get("thumb"))
        .and_then(Value::as_object)
        .or_else(|| {
            v.get("track_covers")
                .and_then(Value::as_array)
                .and_then(|c| c.first())
                .and_then(Value::as_object)
        })
        .and_then(cover_url)
        .unwrap_or_default();
    Some(Track {
        id,
        title,
        artist,
        url,
        duration: v.get("duration").and_then(Value::as_u64).unwrap_or(0),
        cover,
        owner_id,
        audio_id,
        genre: v.get("genre_id").and_then(Value::as_i64).unwrap_or(0),
    })
}

/// Признак того, что VK-ошибка — это «доступ запрещён» (код 15).
/// На такие треки VK не даёт лайкнуть/сохранить, и это не сбой, а ограничение
/// конкретного трека (сообщество, эксклюзив, недоступность для токена).
fn is_access_denied(e: &VkError) -> bool {
    e.0.contains("ошибка 15")
        || e.0.contains("error 15")
        || e.0.to_lowercase().contains("access denied")
}

/// Поставить или убрать лайк треку через VK API.
///
/// Используем оба механизма сразу:
/// - `likes.add` / `likes.delete` (`type=audio`) — собственно лайк;
/// - `audio.add` — добавление в «Мои аудиозаписи» (для него нужен доступ к
///   аудио в токене). Именно `audio.add` попадает в «понравившиеся».
///
/// VK по-разному разрешает лайкать треки из очереди: на часть прав нет
/// (access denied). Это не сбой, поэтому на такие треки не падаем сырой
/// ошибкой, а даём понятное сообщение. Если `likes.add` запрещён, но
/// `audio.add` прошёл — лайк всё равно считается поставленным.
///
/// Возвращает новое состояние лайка (`true` — лайк стоит).
pub fn set_like(token: &str, track: &Track, liked: bool) -> Result<bool, VkError> {
    if track.owner_id == 0 || track.audio_id == 0 {
        return Err(VkError(
            "У трека нет идентификатора VK, поставить лайк нельзя.".into(),
        ));
    }
    let owner = track.owner_id.to_string();
    let item = track.audio_id.to_string();
    if liked {
        // 1) Лайк. Access denied не пробрасываем — всё равно пробуем сохранить
        //    в «Мои аудиозаписи»; другие ошибки — это настоящий сбой.
        match api_get(
            token,
            "likes.add",
            &[
                ("type", "audio".to_string()),
                ("owner_id", owner.clone()),
                ("item_id", item.clone()),
            ],
        ) {
            Err(e) if !is_access_denied(&e) => return Err(e),
            _ => {}
        }
        // 2) Сохранение в «Мои аудиозаписи». Это основная операция: именно она
        //    добавляет трек в «понравившиеся». Если и она запрещена — понятная
        //    ошибка вместо сырого «VK ошибка 15».
        // Сначала проверяем, не добавлен ли трек уже (лайк уже стоит) — иначе
        // повторный лайк добавит дубликат в «Мою музыку».
        if let Ok(true) = is_liked(token, track) {
            return Ok(true);
        }
        if let Err(e) = api_get(
            token,
            "audio.add",
            &[
                ("audio_id", item.clone()),
                ("owner_id", owner.clone()),
            ],
        ) {
            if is_access_denied(&e) {
                return Err(VkError(
                    "VK не позволяет сохранить этот трек (доступ запрещён).".into(),
                ));
            }
            return Err(e);
        }
        Ok(true)
    } else {
        api_get(
            token,
            "likes.delete",
            &[
                ("type", "audio".to_string()),
                ("owner_id", owner),
                ("item_id", item),
            ],
        )?;
        Ok(false)
    }
}

/// Выбрать наибольший из вариантов обложки `photo_<размер>` (чем больше ключ, тем больше фото).
fn cover_url(thumb: &Map<String, Value>) -> Option<String> {
    let mut best: Option<(u64, String)> = None;
    for (k, val) in thumb {
        if let Some(size) = k
            .strip_prefix("photo_")
            .and_then(|s| s.parse::<u64>().ok())
        {
            if let Some(url) = val.as_str() {
                if best.as_ref().map(|(s, _)| size > *s).unwrap_or(true) {
                    best = Some((size, url.to_string()));
                }
            }
        }
    }
    best.map(|(_, url)| url)
}

/// Отформатированный список треков для голосового ответа.
pub fn format_tracks(tracks: &[Track], limit: usize) -> String {
    if tracks.is_empty() {
        return "Ничего не найдено.".to_string();
    }
    let mut out = Vec::new();
    for (i, t) in tracks.iter().take(limit).enumerate() {
        out.push(format!("{}. {} - {}", i + 1, t.artist, t.title));
    }
    out.join("; ")
}

/// Результат поиска для воспроизведения: список треков и признак того, что
/// запрос был конкретной песней (а не артистом).
pub struct PlayResult {
    /// Очередь треков (первый — тот, что играет сразу).
    pub tracks: Vec<Track>,
    /// `true`, если запрос указывал на конкретную песню (название трека
    /// содержится в запросе) — тогда очередь не нужна, играем один трек.
    pub specific: bool,
}

/// Собрать очередь треков по запросу (обычно — название артиста).
/// Ищет `count` треков, убирает дубликаты по id и возвращает до `limit`
/// уникальных треков. Треки, чей исполнитель или название содержит `query`
/// (регистронезависимо), идут первыми (это и есть «популярное исполнителя»),
/// остальные — добираем, чтобы очередь гарантированно не была пустой
/// (у VK-групп поле `artist` в выдаче часто пустое, поэтому полагаться только
/// на него нельзя).
///
/// Если запрос совпал с названием трека (какой-то `title` содержит `query`),
/// `specific` становится `true` — это значит, пользователь просил конкретную
/// песню, и очередь формировать не надо.
pub fn play_result(
    token: &str,
    query: &str,
    count: u32,
    limit: usize,
) -> Result<PlayResult, VkError> {
    if count == 0 {
        return Ok(PlayResult {
            tracks: Vec::new(),
            specific: false,
        });
    }
    let resp = api_get(
        token,
        "audio.search",
        &[
            ("q", query.to_string()),
            ("count", count.to_string()),
            ("offset", "0".into()),
            ("sort", "0".into()),
            ("autocomplete", "1".into()),
        ],
    )?;
    let items = resp
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let q = query.to_lowercase();

    // Определяем, конкретная ли это песня. Запрос — конкретный трек, если
    // название какой-то песни целиком содержится в запросе (например, запрос
    // «Кино Кукушка», трек «Кукушка»), и при этом запрос НЕ совпадает с
    // исполнителем. Иначе считаем запрос артистом/группой и собираем очередь.
    let mut artist_is_query = false;
    let mut has_song = false;
    for v in items.iter().filter_map(track_from) {
        let artist = v.artist.trim().to_lowercase();
        let title = v.title.to_lowercase();
        if !artist.is_empty() && artist == q {
            artist_is_query = true;
        }
        // Название трека целиком встречается в запросе; длина >= 3, чтобы не
        // ловить ложные совпадения вроде односимвольного «кино».
        if title.len() >= 3 && q.contains(&title) {
            has_song = true;
        }
    }
    // Конкретный трек: запрос содержит название песни и НЕ является просто
    // именем артиста. Для «Кино Кукушка» → has_song=true (title «кукушка» в
    // запросе), artist_is_query=false («кино» != «кино кукушка») → specific=true.
    // Для «Кино» → artist_is_query=true → specific=false (собираем очередь).
    let specific = has_song && !artist_is_query;

    // Первый проход — треки, чей исполнитель ИЛИ название содержит запрос.
    // В `seen` записываем только совпавшие треки, чтобы fallback мог добавить
    // остальные (иначе после первого прохода все id уже в `seen`, и fallback
    // не сможет ничего дописать).
    let mut matched: Vec<Track> = Vec::new();
    let mut seen = HashSet::new();
    for v in items.iter().filter_map(track_from) {
        let artist = v.artist.to_lowercase();
        let title = v.title.to_lowercase();
        if (artist.contains(&q) || title.contains(&q)) && seen.insert(v.id.clone()) {
            matched.push(v);
            if matched.len() >= limit {
                break;
            }
        }
    }

    // Fallback — если по запросу нашлось мало, добираем остальные уникальные,
    // чтобы гарантированно было что играть (как раньше, без жёсткого фильтра).
    if matched.len() < limit {
        for v in items.iter().filter_map(track_from) {
            if matched.len() >= limit {
                break;
            }
            if seen.insert(v.id.clone()) {
                matched.push(v);
            }
        }
    }

    Ok(PlayResult {
        tracks: matched,
        specific,
    })
}

/// Собрать настройки токена из мапы настроек.
pub fn token_from(settings: &Map<String, Value>) -> Option<String> {
    settings
        .get("token")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}