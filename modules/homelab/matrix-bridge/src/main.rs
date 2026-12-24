mod client;
mod config;
mod format;
mod gateway;
mod sync_loop;

use std::collections::BTreeMap;
use std::env;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use crate::client::MatrixClient;
use crate::config::{
    Config, DEFAULT_HOMESERVER, default_config_path, default_state_path, load_config, random_hex,
    save_config,
};
use crate::format::format_alert;
use crate::gateway::{GatewayState, build_router};
use crate::sync_loop::{SyncOptions, run_forever};

const USAGE: &str = "\
Usage: mx [--config PATH] <command> [options]

Commands:
  init      Register/log in, create initial rooms, and write config.json
  whoami    Verify Matrix auth and print identity
  send      Send a message or formatted alert to a channel or !room_id
  react     React to an event in a channel or !room_id
  read      Read recent messages from a channel or !room_id
  rooms     List joined rooms and configured channel aliases
  room      Manage rooms (create | join | bind | invite)
  listen    Long-poll /sync for inbound messages and invites
  serve     Run the Bearer-authenticated HTTP gateway (optional --with-sync)
";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("mx: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print!("{USAGE}");
        return Ok(());
    }

    let mut cfg_path: Option<PathBuf> = None;
    if args[0] == "--config" {
        if args.len() < 3 {
            return Err("--config requires a path and command".to_owned());
        }
        cfg_path = Some(PathBuf::from(args.remove(1)));
        args.remove(0);
    }

    let cmd = args.remove(0);
    match cmd.as_str() {
        "init" => cmd_init(cfg_path.as_deref(), &args),
        "whoami" => cmd_whoami(cfg_path.as_deref()),
        "send" => cmd_send(cfg_path.as_deref(), &args),
        "react" => cmd_react(cfg_path.as_deref(), &args),
        "read" => cmd_read(cfg_path.as_deref(), &args),
        "rooms" => cmd_rooms(cfg_path.as_deref(), &args),
        "room" => cmd_room(cfg_path.as_deref(), &args),
        "listen" => cmd_listen(cfg_path.as_deref(), &args),
        "serve" => cmd_serve(cfg_path.as_deref(), &args),
        other => Err(format!("unknown command '{other}'\n{USAGE}")),
    }
}

fn take_opt(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn cmd_init(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    let mut homeserver = DEFAULT_HOMESERVER.to_owned();
    let mut username: Option<String> = None;
    let mut password: Option<String> = None;
    let mut reg_token: Option<String> = None;
    let mut access_token: Option<String> = None;
    let mut display_name: Option<String> = None;
    let mut invites: Vec<String> = Vec::new();
    let mut channels_csv = "alerts,endgrain,comms".to_owned();
    let mut default_channel: Option<String> = None;
    let mut room_prefix = "Water · ".to_owned();
    let mut gateway_listen = config::DEFAULT_LISTEN.to_owned();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--homeserver" => homeserver = take_opt(args, &mut i, "--homeserver")?,
            "--username" => username = Some(take_opt(args, &mut i, "--username")?),
            "--password" => password = Some(take_opt(args, &mut i, "--password")?),
            "--registration-token" => {
                reg_token = Some(take_opt(args, &mut i, "--registration-token")?)
            }
            "--access-token" => access_token = Some(take_opt(args, &mut i, "--access-token")?),
            "--display-name" => display_name = Some(take_opt(args, &mut i, "--display-name")?),
            "--invite" => invites.push(take_opt(args, &mut i, "--invite")?),
            "--channels" => channels_csv = take_opt(args, &mut i, "--channels")?,
            "--default-channel" => {
                default_channel = Some(take_opt(args, &mut i, "--default-channel")?)
            }
            "--room-prefix" => room_prefix = take_opt(args, &mut i, "--room-prefix")?,
            "--gateway-listen" => gateway_listen = take_opt(args, &mut i, "--gateway-listen")?,
            "-h" | "--help" => {
                println!(
                    "Usage: mx init [--homeserver URL] [--username USER] [--password PW] \
                     [--registration-token TOK] [--access-token TOK] [--display-name NAME] \
                     [--invite @user:server] [--channels a,b,c] [--default-channel NAME] \
                     [--room-prefix PREFIX] [--gateway-listen HOST:PORT]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown init flag '{other}'")),
        }
        i += 1;
    }

    if reg_token.is_none()
        && let Ok(env_tok) = env::var("TUWUNEL_REGISTRATION_TOKEN")
        && !env_tok.is_empty()
    {
        reg_token = Some(env_tok);
    }

    let mut client = MatrixClient::new(&homeserver, "");
    for attempt in 0..30 {
        if client.versions().is_ok() {
            break;
        }
        if attempt == 29 {
            return Err(format!("homeserver {homeserver} did not become ready"));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let (user_id, device_id) = if let Some(tok) = access_token {
        client.set_access_token(tok);
        let who = client.whoami().map_err(|e| e.to_string())?;
        let uid = who
            .get("user_id")
            .and_then(|v| v.as_str())
            .ok_or("whoami missing user_id")?
            .to_owned();
        let dev = who
            .get("device_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        (uid, dev)
    } else {
        let user = username.ok_or("--username or --access-token is required")?;
        let explicit_pw = password.is_some();
        let pw = match password {
            Some(p) => p,
            None => random_hex(24)?,
        };
        let auth = if let Some(rtok) = reg_token.as_deref() {
            match client.register(&user, &pw, Some(rtok), "matrix-bridge") {
                Ok(a) => a,
                Err(err) if err.errcode.as_deref() == Some("M_USER_IN_USE") => {
                    if !explicit_pw {
                        return Err(format!(
                            "user '{user}' already exists; pass --password or --access-token"
                        ));
                    }
                    client
                        .login(&user, &pw, "matrix-bridge")
                        .map_err(|e| e.to_string())?
                }
                Err(err) => return Err(err.to_string()),
            }
        } else {
            client
                .login(&user, &pw, "matrix-bridge")
                .map_err(|e| e.to_string())?
        };
        (auth.user_id, auth.device_id)
    };

    if let Some(dn) = display_name.as_deref()
        && !dn.is_empty()
    {
        client
            .set_display_name(&user_id, dn)
            .map_err(|e| e.to_string())?;
    }

    let resolved_path = cfg_path
        .map(PathBuf::from)
        .unwrap_or_else(default_config_path);
    let mut channels: BTreeMap<String, String> = BTreeMap::new();
    let mut existing_gw_token = String::new();
    if resolved_path.exists()
        && let Ok(old) = load_config(Some(&resolved_path))
    {
        channels = old.channels;
        existing_gw_token = old.gateway.token;
    }

    let requested: Vec<String> = channels_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();

    for ch in &requested {
        if channels.contains_key(ch) {
            continue;
        }
        let mut chars = ch.chars();
        let cap = match chars.next() {
            Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
            None => ch.clone(),
        };
        let room_title = format!("{room_prefix}{cap}");
        let topic = format!("mx channel: {ch}");
        let rid = client
            .create_room(&room_title, Some(&topic), &invites)
            .map_err(|e| e.to_string())?;
        println!("created channel '{ch}' -> {rid}");
        channels.insert(ch.clone(), rid);
    }

    let def_ch = default_channel
        .or_else(|| requested.first().cloned())
        .or_else(|| channels.keys().next().cloned())
        .unwrap_or_else(|| "alerts".to_owned());

    let mut cfg = Config {
        homeserver: homeserver.trim_end_matches('/').to_owned(),
        user_id: user_id.clone(),
        access_token: String::new(),
        device_id,
        default_channel: def_ch.clone(),
        allowed_senders: invites,
        channels,
        gateway: config::GatewayConfig {
            listen: gateway_listen,
            token: existing_gw_token,
        },
    };
    // Preserve token obtained by client
    let who_tok = client_token_via_config(&client);
    cfg.access_token = who_tok;
    cfg.ensure_gateway_token()?;
    let saved = save_config(&cfg, Some(&resolved_path))?;
    println!(
        "saved config -> {} (user={user_id}, default_channel={def_ch})",
        saved.display()
    );
    Ok(())
}

fn client_token_via_config(client: &MatrixClient) -> String {
    // Extract via helper method on MatrixClient
    client.access_token().to_owned()
}

fn cmd_whoami(cfg_path: Option<&Path>) -> Result<(), String> {
    let cfg = load_config(cfg_path)?;
    let client = MatrixClient::from_config(&cfg);
    let mut info = client.whoami().map_err(|e| e.to_string())?;
    if let Some(obj) = info.as_object_mut() {
        obj.insert("homeserver".to_owned(), json!(client.homeserver()));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&info).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn cmd_send(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    let mut channel: Option<String> = None;
    let mut title: Option<String> = None;
    let mut level = "info".to_owned();
    let mut source: Option<String> = None;
    let mut url: Option<String> = None;
    let mut notice = false;
    let mut reply_to: Option<String> = None;
    let mut as_json = false;
    let mut words: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-c" | "--channel" => channel = Some(take_opt(args, &mut i, "--channel")?),
            "--title" => title = Some(take_opt(args, &mut i, "--title")?),
            "--level" => level = take_opt(args, &mut i, "--level")?,
            "--source" => source = Some(take_opt(args, &mut i, "--source")?),
            "--url" => url = Some(take_opt(args, &mut i, "--url")?),
            "--notice" => notice = true,
            "--reply-to" => reply_to = Some(take_opt(args, &mut i, "--reply-to")?),
            "--json" => as_json = true,
            "-h" | "--help" => {
                println!(
                    "Usage: mx send [-c CHANNEL] [--title TITLE] [--level info|ok|warn|error|urgent] \
                     [--source SRC] [--url URL] [--notice] [--reply-to EVENT_ID] [--json] <message | ->"
                );
                return Ok(());
            }
            "--" => {
                words.extend(args[i + 1..].iter().cloned());
                break;
            }
            w => words.push(w.to_owned()),
        }
        i += 1;
    }

    let text = if words.len() == 1 && words[0] == "-" {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("failed reading stdin: {e}"))?;
        buf.trim_end_matches('\n').to_owned()
    } else {
        words.join(" ")
    };

    if text.is_empty() && title.is_none() {
        return Err("message text or --title is required".to_owned());
    }

    let cfg = load_config(cfg_path)?;
    let room_id = cfg.resolve_room(channel.as_deref())?;
    let client = MatrixClient::from_config(&cfg);

    let event_id = if let Some(t) = title.as_deref() {
        let (plain, html) = format_alert(t, &text, &level, source.as_deref(), url.as_deref());
        client
            .send_text(&room_id, &plain, Some(&html), notice, reply_to.as_deref())
            .map_err(|e| e.to_string())?
    } else {
        client
            .send_text(&room_id, &text, None, notice, reply_to.as_deref())
            .map_err(|e| e.to_string())?
    };

    if as_json {
        println!("{}", json!({ "room_id": room_id, "event_id": event_id }));
    } else {
        println!("{event_id}");
    }
    Ok(())
}

fn cmd_react(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    if args.len() != 3 {
        return Err("Usage: mx react <channel|!room_id> <event_id> <key>".to_owned());
    }
    let cfg = load_config(cfg_path)?;
    let room_id = cfg.resolve_room(Some(&args[0]))?;
    let client = MatrixClient::from_config(&cfg);
    let ev_id = client
        .react(&room_id, &args[1], &args[2])
        .map_err(|e| e.to_string())?;
    println!("{ev_id}");
    Ok(())
}

fn cmd_read(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    let mut channel: Option<String> = None;
    let mut limit: usize = 20;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-n" | "--limit" => {
                let raw = take_opt(args, &mut i, "--limit")?;
                limit = raw
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --limit '{raw}'"))?;
            }
            "--json" => as_json = true,
            "-h" | "--help" => {
                println!("Usage: mx read [CHANNEL] [-n LIMIT] [--json]");
                return Ok(());
            }
            pos if channel.is_none() => channel = Some(pos.to_owned()),
            other => return Err(format!("unexpected argument '{other}'")),
        }
        i += 1;
    }

    let cfg = load_config(cfg_path)?;
    let room_id = cfg.resolve_room(channel.as_deref())?;
    let client = MatrixClient::from_config(&cfg);
    let msgs = client
        .get_messages(&room_id, limit)
        .map_err(|e| e.to_string())?;

    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&msgs).map_err(|e| e.to_string())?
        );
    } else {
        for m in msgs {
            println!("[{}] {}: {}", m.timestamp_ms, m.sender, m.body);
        }
    }
    Ok(())
}

fn cmd_rooms(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    let as_json = args.iter().any(|a| a == "--json");
    let cfg = load_config(cfg_path)?;
    let client = MatrixClient::from_config(&cfg);
    let joined = client.joined_rooms().map_err(|e| e.to_string())?;

    if as_json {
        let mut rows = Vec::new();
        for rid in joined {
            let name = client.room_name(&rid).unwrap_or(None);
            rows.push(json!({
                "room_id": rid,
                "name": name,
                "channel": cfg.channel_for_room(&rid),
            }));
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    if joined.is_empty() {
        println!("(no joined rooms)");
        return Ok(());
    }
    for rid in joined {
        let name = client
            .room_name(&rid)
            .unwrap_or(None)
            .unwrap_or_else(|| "(unnamed)".to_owned());
        match cfg.channel_for_room(&rid) {
            Some(alias) => println!("{rid}  {name}  [{alias}]"),
            None => println!("{rid}  {name}"),
        }
    }
    Ok(())
}

fn cmd_room(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("Usage: mx room <create|join|bind|invite> ...".to_owned());
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    match sub {
        "create" => {
            let mut name: Option<String> = None;
            let mut alias: Option<String> = None;
            let mut topic: Option<String> = None;
            let mut invites: Vec<String> = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--alias" => alias = Some(take_opt(rest, &mut i, "--alias")?),
                    "--topic" => topic = Some(take_opt(rest, &mut i, "--topic")?),
                    "--invite" => invites.push(take_opt(rest, &mut i, "--invite")?),
                    pos if name.is_none() => name = Some(pos.to_owned()),
                    other => return Err(format!("unexpected argument '{other}'")),
                }
                i += 1;
            }
            let room_name =
                name.ok_or("Usage: mx room create NAME [--alias CH] [--invite MXID]")?;
            let mut cfg = load_config(cfg_path)?;
            if invites.is_empty() {
                invites = cfg.allowed_senders.clone();
            }
            let client = MatrixClient::from_config(&cfg);
            let rid = client
                .create_room(&room_name, topic.as_deref(), &invites)
                .map_err(|e| e.to_string())?;
            if let Some(al) = alias.as_ref() {
                cfg.channels.insert(al.clone(), rid.clone());
                save_config(&cfg, cfg_path)?;
            }
            println!(
                "{}",
                json!({ "room_id": rid, "alias": alias, "invited": invites })
            );
            Ok(())
        }
        "join" => {
            let mut target: Option<String> = None;
            let mut alias: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--alias" => alias = Some(take_opt(rest, &mut i, "--alias")?),
                    pos if target.is_none() => target = Some(pos.to_owned()),
                    other => return Err(format!("unexpected argument '{other}'")),
                }
                i += 1;
            }
            let room = target.ok_or("Usage: mx room join ROOM_ID [--alias CH]")?;
            let mut cfg = load_config(cfg_path)?;
            let client = MatrixClient::from_config(&cfg);
            let rid = client.join(&room).map_err(|e| e.to_string())?;
            if let Some(al) = alias.as_ref() {
                cfg.channels.insert(al.clone(), rid.clone());
                save_config(&cfg, cfg_path)?;
            }
            println!("{}", json!({ "room_id": rid, "alias": alias }));
            Ok(())
        }
        "bind" => {
            if rest.len() != 2 {
                return Err("Usage: mx room bind CHANNEL ROOM_ID".to_owned());
            }
            let mut cfg = load_config(cfg_path)?;
            cfg.channels.insert(rest[0].clone(), rest[1].clone());
            save_config(&cfg, cfg_path)?;
            println!("bound '{}' -> {}", rest[0], rest[1]);
            Ok(())
        }
        "invite" => {
            if rest.len() != 2 {
                return Err("Usage: mx room invite CHANNEL USER_ID".to_owned());
            }
            let cfg = load_config(cfg_path)?;
            let rid = cfg.resolve_room(Some(&rest[0]))?;
            let client = MatrixClient::from_config(&cfg);
            client.invite(&rid, &rest[1]).map_err(|e| e.to_string())?;
            println!("invited {} to {rid}", rest[1]);
            Ok(())
        }
        other => Err(format!(
            "unknown room subcommand '{other}' (expected create|join|bind|invite)"
        )),
    }
}

fn cmd_listen(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    let mut auto_join = true;
    let mut print_json = false;
    let mut exec_cmd: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--no-auto-join" => auto_join = false,
            "--json" => print_json = true,
            "--exec" => exec_cmd = Some(take_opt(args, &mut i, "--exec")?),
            "-h" | "--help" => {
                println!("Usage: mx listen [--json] [--no-auto-join] [--exec CMD]");
                return Ok(());
            }
            other => return Err(format!("unknown listen flag '{other}'")),
        }
        i += 1;
    }

    let resolved = cfg_path
        .map(PathBuf::from)
        .unwrap_or_else(default_config_path);
    let cfg = load_config(Some(&resolved))?;
    let client = MatrixClient::from_config(&cfg);
    let opts = SyncOptions {
        config_path: Some(resolved.clone()),
        state_path: default_state_path(&resolved),
        auto_join,
        exec_cmd,
        print_json,
        print_events: true,
    };
    let stop = Arc::new(AtomicBool::new(false));
    run_forever(client, cfg, opts, stop);
    Ok(())
}

fn cmd_serve(cfg_path: Option<&Path>, args: &[String]) -> Result<(), String> {
    let mut listen_override: Option<String> = None;
    let mut with_sync = false;
    let mut exec_cmd: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--listen" => listen_override = Some(take_opt(args, &mut i, "--listen")?),
            "--with-sync" => with_sync = true,
            "--exec" => exec_cmd = Some(take_opt(args, &mut i, "--exec")?),
            "-h" | "--help" => {
                println!("Usage: mx serve [--listen HOST:PORT] [--with-sync] [--exec CMD]");
                return Ok(());
            }
            other => return Err(format!("unknown serve flag '{other}'")),
        }
        i += 1;
    }

    let resolved = cfg_path
        .map(PathBuf::from)
        .unwrap_or_else(default_config_path);
    let mut cfg = load_config(Some(&resolved))?;
    if cfg.gateway.token.is_empty() {
        cfg.ensure_gateway_token()?;
        save_config(&cfg, Some(&resolved))?;
    }
    let listen_addr = listen_override.unwrap_or_else(|| cfg.gateway.listen.clone());
    let client = MatrixClient::from_config(&cfg);

    let stop = Arc::new(AtomicBool::new(false));
    let sync_handle = if with_sync {
        let sync_client = client.clone();
        let sync_cfg = cfg.clone();
        let sync_stop = stop.clone();
        let opts = SyncOptions {
            config_path: Some(resolved.clone()),
            state_path: default_state_path(&resolved),
            auto_join: true,
            exec_cmd,
            print_json: false,
            print_events: false,
        };
        Some(std::thread::spawn(move || {
            run_forever(sync_client, sync_cfg, opts, sync_stop);
        }))
    } else {
        None
    };

    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("tokio runtime failed: {e}"))?;
    let stop_sig = stop.clone();
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(&listen_addr)
            .await
            .map_err(|e| format!("failed to bind {listen_addr}: {e}"))?;
        eprintln!("matrix-bridge: listening on http://{listen_addr}");
        let state = GatewayState {
            client,
            cfg: Arc::new(cfg),
            config_path: Some(resolved),
        };
        axum::serve(listener, build_router(state))
            .with_graceful_shutdown(async move {
                let _ = tokio::signal::ctrl_c().await;
                stop_sig.store(true, Ordering::Relaxed);
            })
            .await
            .map_err(|e| format!("server error: {e}"))
    })?;

    stop.store(true, Ordering::Relaxed);
    if let Some(h) = sync_handle {
        let _ = h.join();
    }
    Ok(())
}
