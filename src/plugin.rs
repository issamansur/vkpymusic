//! Точка входа плагина: инструменты для модели, быстрые команды и связывание
//! VK API, авторизации, плеера и паузы на разговор.
//!
//! Разделяемое состояние (токен, креды) хранится в `Arc<Mutex<..>>`, чтобы клоны
//! внутри async-будущего из `request()` ссылались на одни и те же данные и могли
//! обновлять токен после ввода СМС-кода.

use crate::auth::{self, AuthErr, Creds};
use crate::player::Player;
use crate::talk::TalkWatcher;
use crate::vk::{self, Track};
use jarvis_plugin_sdk::{Map, Plugin, Response, Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const NO_TOKEN: &str = "Не получен VK токен для аудио. Укажите логин и пароль в настройках (или готовый токен) и проверьте токен командой «проверь вк токен».";

pub struct VkPlugin {
    player: Arc<Player>,
    data_dir: PathBuf,
    token: Arc<Mutex<String>>,
    creds: Arc<Mutex<Creds>>,
    talk_enabled: Arc<AtomicBool>,
}

impl VkPlugin {
    pub fn new(settings: &Map<String, Value>) -> VkPlugin {
        VkPlugin {
            player: Player::new(),
            data_dir: auth::data_dir(),
            token: Arc::new(Mutex::new(resolve_initial_token(settings))),
            creds: Arc::new(Mutex::new(Creds::from_settings(settings))),
            talk_enabled: Arc::new(AtomicBool::new(
                settings
                    .get("pause_on_talk")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )),
        }
    }

    /// Запустить фоновый наблюдатель паузы на разговор.
    pub fn start_talk_watcher(&self) {
        let enabled = self.talk_enabled.load(Ordering::SeqCst);
        TalkWatcher::new(enabled, Arc::clone(&self.player)).spawn();
    }

    fn settings_changed(&self, settings: &Map<String, Value>) {
        *self.token.lock().unwrap() = resolve_initial_token(settings);
        *self.creds.lock().unwrap() = Creds::from_settings(settings);
        let on = settings
            .get("pause_on_talk")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        self.talk_enabled.store(on, Ordering::SeqCst);
    }
}

/// Начальный токен: настройки → сохранённый в файле.
fn resolve_initial_token(settings: &Map<String, Value>) -> String {
    if let Some(t) = vk::token_from(settings) {
        return t;
    }
    auth::load_token(&auth::data_dir()).unwrap_or_default()
}

fn tools() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "name": "vk_search",
            "description": "Ищет музыку в ВКонтакте и возвращает короткий список найденных треков (без воспроизведения).",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Название песни или исполнитель"}
                },
                "required": ["query"]
            }
        }),
        json!({
            "type": "function",
            "name": "vk_login",
            "description": "Входит во ВКонтакте по логину и паролю из настроек, получает токен и сохраняет его. Вызывай, если токен ещё не получен.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "type": "function",
            "name": "vk_submit_code",
            "description": "Вводит код подтверждения входа ВКонтакте: СМС, приложение-аутентификатор или последние цифры входящего звонка.",
            "parameters": {
                "type": "object",
                "properties": {
                    "code": {"type": "string", "description": "Цифровой код подтверждения VK"}
                },
                "required": ["code"]
            }
        }),
    ]
}

impl Plugin for VkPlugin {
    fn tools(&self) -> Vec<Value> {
        tools()
    }

    fn configure(&self, settings: Map<String, Value>) {
        self.settings_changed(&settings);
    }

    fn request(&self, method: &str, params: Value) -> Response<'_> {
        let method = method.to_owned();
        let params = params.clone();
        let player = Arc::clone(&self.player);
        let token = Arc::clone(&self.token);
        let creds = Arc::clone(&self.creds);
        let data_dir = self.data_dir.clone();

        Box::pin(async move {
            match method.as_str() {
                "command" => {
                    let text = params.as_str().unwrap_or("");
                    eprintln!("vkpymusic: command <<< {:?}", text);
                    // «вк код <число>» — ввод кода двухфакторного подтверждения VK.
                    if let Some(code) = text.strip_prefix("вк код ") {
                        let code = code.trim();
                        if !code.is_empty() && code.chars().all(|c| c.is_ascii_digit()) {
                            return match submit_code(&creds, &token, &data_dir, code) {
                                Ok(msg) => Ok(json!(msg)),
                                Err(AuthErr::Message(m)) => Ok(json!(m)),
                                Err(AuthErr::CodeRequested(m)) => Ok(json!(m)),
                            };
                        }
                    }
                    match text {
                        "стоп музыка" | "останови музыку" => {
                            player.stop();
                            Ok(json!("Остановил музыку."))
                        }
                        "пауза" => {
                            if player.pause() {
                                Ok(json!("Пауза."))
                            } else {
                                Ok(Value::Null)
                            }
                        }
                        "продолжи музыку" | "продолжить" => {
                            if player.resume() {
                                Ok(json!("Продолжил."))
                            } else {
                                Ok(Value::Null)
                            }
                        }
                        "что играет" | "какая музыка" => {
                            Ok(json!(status(&player)))
                        }
                        "проверь вк токен" | "статус вк музыки" => {
                            let msg = ensure_token(&creds, &token, &data_dir);
                            if !msg.is_empty() {
                                return Ok(json!(msg));
                            }
                            let t = current_token(&token, &data_dir);
                            match vk::check_token(&t) {
                                Ok(name) => {
                                    Ok(json!(format!("Токен действителен. Профиль: {}", name)))
                                }
                                Err(e) => Ok(json!(e.to_string())),
                            }
                        }
                        _ => Ok(Value::Null),
                    }
                }
                "tool" => {
                    let name = params["name"].as_str().unwrap_or("");
                    let args = &params["arguments"];
                    let result = match name {
                        "vk_search" => {
                            let msg = ensure_token(&creds, &token, &data_dir);
                            if !msg.is_empty() {
                                msg
                            } else {
                                let t = current_token(&token, &data_dir);
                                let q = args["query"].as_str().unwrap_or("");
                                match vk::search(&t, q, 5) {
                                    Ok(tracks) => vk::format_tracks(&tracks, 5),
                                    Err(e) => e.to_string(),
                                }
                            }
                        }
                        "vk_login" => {
                            let msg = ensure_token(&creds, &token, &data_dir);
                            if msg.is_empty() {
                                "Токен уже получен.".to_string()
                            } else {
                                msg
                            }
                        }
                        "vk_submit_code" => {
                            let code = args["code"].as_str().unwrap_or("").trim();
                            if code.is_empty() || !code.chars().all(|c| c.is_ascii_digit()) {
                                "Укажите цифровой код из СМС.".to_string()
                            } else {
                                match submit_code(&creds, &token, &data_dir, code) {
                                    Ok(msg) => msg,
                                    Err(AuthErr::Message(m)) => m,
                                    Err(AuthErr::CodeRequested(m)) => m,
                                }
                            }
                        }
                        _ => "Неизвестный инструмент.".to_string(),
                    };
                    Ok(json!(result))
                }
                // Контракт музыкального провайдера ядра (provides: ["music"]).
                // Ядро вызывает Plugin::request("music", {op, args}).
                "music" => {
                    let op = params.get("op").and_then(Value::as_str).unwrap_or("");
                    let args = params.get("args").cloned().unwrap_or(Value::Null);
                    match handle_music(op, &args, &player, &token, &creds, &data_dir) {
                        Ok(v) => Ok(v),
                        Err(e) => Err(e),
                    }
                }
                // Приглушение во время речи (provides: ["music"], опционально).
                // Плеер выводит через aplay без отдельного управления громкостью —
                // возвращаем "неизвестная команда", и ядро перестанет слать "volume".
                "volume" => Err("неизвестная команда".into()),
                _ => Ok(Value::Null),
            }
        })
    }

    fn stop(&self) {
        self.player.stop();
    }
}

/// Ответ музыкального провайдера: текущее состояние (Remote) по контракту ядра.
fn remote(player: &Player) -> Value {
    let n = player.status();
    json!({
        "playing": n.playing,
        "active": n.playing,
        "paused": n.paused,
        "repeat": false,
        "cur": {
            "ID": n.id,
            "Title": n.title,
            "Author": n.artist,
        },
        "dur": n.duration as f64,
        "pos": player.pos(),
        "status": status(player),
    })
}

/// Снапшот для веб-панели (op "snapshot").
fn snapshot(player: &Player) -> Value {
    let n = player.status();
    // Следующие треки очереди (для веб-панели и can_next).
    let next: Vec<Value> = player
        .queue_preview(20)
        .into_iter()
        .map(|t| track_to_json(&t))
        .collect();
    let queue_len = player.queue_len();
    // Недавно проигранные треки («недавно играло») — с обложками.
    let history: Vec<Value> = player
        .recent_tracks(12)
        .into_iter()
        .map(|t| track_to_json(&t))
        .collect();
    json!({
        "source": "vk",
        "source_name": "ВКонтакте",
        "playing": n.playing,
        "paused": n.paused,
        "loading": false,
        "track": {
            "ID": n.id,
            "Title": n.title,
            "Author": n.artist,
        },
        "pos": player.pos(),
        "dur": n.duration as f64,
        "next": next,
        "history": history,
        "queue": queue_len,
        "can_next": queue_len > 0,
        "can_like": true,
        "liked": n.liked,
        "repeat": false,
        "cover": n.cover.clone(),
        "link": n.cover.clone(),
        "error": "",
    })
}

/// Обновить статус лайка текущего трека из VK («Мои аудиозаписи»). Статус
/// живёт на сервере, поэтому корректно переживает перезапуск плагина без
/// хранения на диске: сверяем текущий трек со списком лайкнутых.
fn sync_liked(player: &Arc<Player>, token: &str) {
    let Some(track) = player.current_track() else {
        return;
    };
    if track.owner_id == 0 || track.audio_id == 0 {
        return;
    }
    // Точная проверка по исходным owner_id+audio_id трека из поиска. Сверка
    // с «Моими аудиозаписями» не надёжна: при добавлении в библиотеку VK
    // выдаёт треку другой идентификатор.
    if let Ok(liked) = vk::is_liked(token, &track) {
        if liked != player.status().liked {
            player.set_liked(liked);
        }
    }
}

/// Обработать RPC-запрос "music" от ядра (контракт provides: ["music"]).
fn handle_music(
    op: &str,
    args: &Value,
    player: &Arc<Player>,
    token: &Arc<Mutex<String>>,
    creds: &Arc<Mutex<Creds>>,
    data_dir: &std::path::Path,
) -> Result<Value, String> {
    match op {
        "play" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
            if query.is_empty() {
                return Err("Укажите, что включить.".into());
            }
            let msg = ensure_token(creds, token, data_dir);
            if !msg.is_empty() {
                return Err(msg);
            }
            let t = current_token(token, data_dir);
            // Алгоритм: сначала ищем по жанру (если запрос — известный жанр
            // вроде «джаз», «рок-н-ролл»), а если жанр не дал результатов —
            // проваливаемся в обычный поиск по группе/названию ниже.
            if vk::genre_id(query).is_some() {
                let tracks =
                    vk::genre_tracks(&t, query, 44, 44).map_err(|e| e.to_string())?;
                if !tracks.is_empty() {
                    let mut queue = tracks.into_iter();
                    let track = queue.next().unwrap();
                    let rest: Vec<_> = queue.collect();
                    if rest.is_empty() {
                        player.play(track.clone());
                    } else {
                        player.play_queue(track.clone(), rest);
                    }
                    sync_liked(player, &t);
                    return Ok(json!({
                        "value": track_to_json(&track),
                        "state": remote(player),
                    }));
                }
                // Жанр пуст — переходим к обычному поиску по названию/группе.
            }
            // Иначе — обычный поиск. `specific` — true, если запрос указывал
            // на конкретную песню (название трека в запросе). Тогда играем
            // одиночно без очереди. Иначе — это артист/группа: собираем очередь
            // популярных треков (первый играет, остальные в очереди).
            let res = vk::play_result(&t, query, 50, 44).map_err(|e| e.to_string())?;
            let mut queue = res.tracks.into_iter();
            match queue.next() {
                Some(track) => {
                    let rest: Vec<_> = queue.collect();
                    if res.specific || rest.is_empty() {
                        player.play(track.clone());
                    } else {
                        player.play_queue(track.clone(), rest);
                    }
                    sync_liked(player, &t);
                    Ok(json!({
                        "value": track_to_json(&track),
                        "state": remote(player),
                    }))
                }
                None => Err(format!("По запросу «{}» ничего не найдено.", query)),
            }
        }
        "pause" => {
            player.pause();
            Ok(json!({"value": true, "state": remote(player)}))
        }
        "resume" => {
            player.resume();
            Ok(json!({"value": true, "state": remote(player)}))
        }
        "stop" => {
            player.clear_queue();
            player.stop();
            Ok(json!({"value": true, "state": remote(player)}))
        }
        "next" | "related" => {
            // `next` — кнопка веб-панели; `related` — голосовая команда
            // «следующий»/«дальше»/«переключи», которую ядро шлёт как op `related`
            // (music.rs). Обе — переключение на следующий трек очереди.
            if player.next() {
                // Для `related` ядро строит ответ через format_related_reply,
                // читая `title` трека из value, поэтому отдаём сам трек.
                let track = player.current_track();
                match track {
                    Some(t) => Ok(json!({
                        "value": track_to_json(&t),
                        "state": remote(player),
                    })),
                    None => Ok(json!({"value": true, "state": remote(player)})),
                }
            } else {
                Err("Очередь пуста.".into())
            }
        }
        "state" => Ok(json!({"state": remote(player)})),
        "snapshot" => Ok(json!({"value": snapshot(player)})),
        "seek" => {
            // Контракт ядра: {"delta": <сек>, "abs": <bool>}.
            // abs=true — delta это абсолютная позиция; abs=false — относительный
            // сдвиг от текущей позиции (pos + delta).
            match args.get("delta").and_then(Value::as_f64) {
                Some(delta) => {
                    let abs = args.get("abs").and_then(Value::as_bool).unwrap_or(false);
                    let pos = if abs { delta } else { player.pos() + delta };
                    if player.seek(pos) {
                        Ok(json!({"value": true, "state": remote(player)}))
                    } else {
                        Err("Сейчас нечего перематывать.".into())
                    }
                }
                None => Err("Не указана позиция для перемотки.".into()),
            }
        }
        "like" => {
            // Контракт ядра: args = {"liked": <bool>} — поставить/убрать лайк.
            let liked = args.get("liked").and_then(Value::as_bool).unwrap_or(true);
            let msg = ensure_token(creds, token, data_dir);
            if !msg.is_empty() {
                return Err(msg);
            }
            let t = current_token(token, data_dir);
            let track = player
                .current_track()
                .ok_or_else(|| "Сейчас ничего не играет.".to_string())?;
            let new_liked = vk::set_like(&t, &track, liked).map_err(|e| e.to_string())?;
            player.set_liked(new_liked);
            Ok(json!({
                "value": true,
                "liked": new_liked,
                "state": remote(player),
            }))
        }
        "play_liked" => {
            // Контракт ядра: args = {"shuffle": bool, "queue": bool}.
            // Берём «Мои аудиозаписи» (лайкнутые через audio.add), перемешиваем
            // и собираем полную очередь. «Понравившиеся» всегда играем в
            // случайном порядке, поэтому перемешиваем независимо от флага
            // shuffle, который ядро передаёт (true только если явно попросили
            // «вперемешку»).
            let msg = ensure_token(creds, token, data_dir);
            if !msg.is_empty() {
                return Err(msg);
            }
            let t = current_token(token, data_dir);
            let mut tracks = vk::liked_music(&t, 200).map_err(|e| e.to_string())?;
            if tracks.is_empty() {
                return Err("В понравившихся пока нет треков.".into());
            }
            if tracks.len() > 1 {
                shuffle_tracks(&mut tracks);
            }
            let mut queue = tracks.into_iter();
            match queue.next() {
                Some(track) => {
                    let rest: Vec<_> = queue.collect();
                    if rest.is_empty() {
                        player.play(track.clone());
                    } else {
                        player.play_queue(track.clone(), rest);
                    }
                    sync_liked(player, &t);
                    Ok(json!({
                        "value": track_to_json(&track),
                        "state": remote(player),
                    }))
                }
                None => Err("В понравившихся нет треков.".into()),
            }
        }
        "play_id" => {
            // Клик по треку в списке «Очередь»/«Недавно играло»: ядро шлёт
            // {"id": <ID>, "title": ..., "author": ...}. Ищем трек в плеере
            // (current/queue/recent) и ставим его играть.
            let id = args.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            if id.is_empty() {
                return Err("Не указан id трека.".into());
            }
            // После `unqueue` трек уже изъят из очереди — проверяем и его.
            let track = player.take_removed().or_else(|| player.take_by_id(&id));
            match track {
                Some(track) => {
                    player.play(track.clone());
                    if current_token(token, data_dir).is_empty() {
                        let msg = ensure_token(creds, token, data_dir);
                        if !msg.is_empty() {
                            return Err(msg);
                        }
                    }
                    let t = current_token(token, data_dir);
                    sync_liked(player, &t);
                    Ok(json!({
                        "value": track_to_json(&track),
                        "state": remote(player),
                    }))
                }
                None => Err("Трек не найден.".into()),
            }
        }
        "unqueue" => {
            // Убрать трек из очереди по индексу (UI «Очередь» → «Убрать» / клик).
            // Удалённый трек сохраняется в `removed` для последующего play_id.
            match args.get("index").and_then(Value::as_u64) {
                Some(i) => {
                    if player.unqueue(i as usize) {
                        Ok(json!({"value": true, "state": remote(player)}))
                    } else {
                        Err("Неверный номер в очереди.".into())
                    }
                }
                None => Err("Не указан номер в очереди.".into()),
            }
        }
        "enqueue" | "prev" | "repeat"
        | "play_playlist" | "propose" | "respond" => {
            Err("неизвестная команда".into())
        }
        _ => Err(format!("неизвестная команда: {}", op)),
    }
}

/// Track в формате контракта ядра.
fn track_to_json(t: &Track) -> Value {
    json!({
        "ID": t.id,
        "Title": t.title,
        "Author": t.artist,
        "Url": t.url,
        "cover": t.cover,
        "Art": t.cover,
        "art": t.cover,
    })
}

/// Перемешать треки в случайном порядке (in-place) без внешних зависимостей
/// (xorshift32 + Фишер-Йетс, семя из системных часов).
fn shuffle_tracks(tracks: &mut [Track]) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0x9E3779B9);
    let mut state = seed | 1;
    // xorshift32
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for i in (1..tracks.len()).rev() {
        let j = (next() as usize) % (i + 1);
        tracks.swap(i, j);
    }
}

fn status(player: &Player) -> String {
    let n = player.status();
    if !n.playing {
        "Сейчас ничего не играет.".to_string()
    } else if n.paused {
        format!("На паузе: {} - {}.", n.artist, n.title)
    } else {
        format!("Играет: {} - {}.", n.artist, n.title)
    }
}

/// Текущий токен: из памяти или из файла.
fn current_token(token: &Arc<Mutex<String>>, data_dir: &std::path::Path) -> String {
    let mem = token.lock().unwrap().clone();
    if !mem.is_empty() {
        return mem;
    }
    auth::load_token(data_dir).unwrap_or_default()
}

/// Если токена нет — попытка автовхода по логину/паролю. Возвращает непустое сообщение
/// об ошибке, либо пустую строку, если токен теперь есть.
fn ensure_token(
    creds: &Arc<Mutex<Creds>>,
    token: &Arc<Mutex<String>>,
    data_dir: &std::path::Path,
) -> String {
    if !current_token(token, data_dir).is_empty() {
        return String::new();
    }
    let c = creds.lock().unwrap().clone();
    if !c.valid() {
        return NO_TOKEN.to_string();
    }
    match auth::request_token(&c) {
        Ok(tok) => {
            *token.lock().unwrap() = tok.clone();
            auth::save_token(data_dir, &tok);
            String::new()
        }
        // VK запросил подтверждение (2FA/OTP). Если код уже задан в конфиге
        // (otp_code), отправляем его автоматически, не требуя голосовой команды.
        Err(AuthErr::CodeRequested(_)) if c.has_otp() => {
            match auth::submit_code(&c, &c.otp_code) {
                Ok(tok) => {
                    *token.lock().unwrap() = tok.clone();
                    auth::save_token(data_dir, &tok);
                    String::new()
                }
                Err(AuthErr::CodeRequested(m)) => m,
                Err(AuthErr::Message(m)) => m,
            }
        }
        Err(AuthErr::Message(m)) => m,
        Err(AuthErr::CodeRequested(m)) => m,
    }
}

/// Ввод СМС-кода и сохранение токена.
fn submit_code(
    creds: &Arc<Mutex<Creds>>,
    token: &Arc<Mutex<String>>,
    data_dir: &std::path::Path,
    code: &str,
) -> Result<String, AuthErr> {
    let c = creds.lock().unwrap().clone();
    match auth::submit_code(&c, code) {
        Ok(tok) => {
            *token.lock().unwrap() = tok.clone();
            auth::save_token(data_dir, &tok);
            Ok("Токен получен и сохранён.".to_string())
        }
        Err(e) => Err(e),
    }
}
