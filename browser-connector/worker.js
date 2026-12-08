"use strict";

const HOST = "com.feedless_yt.cookies";
const RECONNECT_ALARM = "feedless-reconnect";
const COOKIE_LIMIT = 1024;
const MESSAGE_LIMIT = 512 * 1024;
let port = null;
let busy = null;
let pending = null;

function youtubeDomain(domain) {
    if (typeof domain !== "string") return false;
    const host = domain.startsWith(".") ? domain.slice(1) : domain;
    return host === "youtube.com" || host.endsWith(".youtube.com");
}

function snapshot(cookies) {
    const result = cookies
        .filter(cookie => youtubeDomain(cookie.domain) && !cookie.partitionKey)
        .map(cookie => {
            const item = {
                domain: cookie.domain,
                path: cookie.path,
                name: cookie.name,
                value: cookie.value,
                secure: cookie.secure,
                httpOnly: cookie.httpOnly,
                hostOnly: cookie.hostOnly,
                session: cookie.session,
            };
            if (!cookie.session) {
                if (!Number.isFinite(cookie.expirationDate) || cookie.expirationDate <= 0) {
                    throw new Error("Invalid cookie expiry");
                }
                item.expirationDate = Math.floor(cookie.expirationDate);
            }
            return item;
        });
    if (result.length > COOKIE_LIMIT) throw new Error("Too many YouTube cookies");
    return result;
}

async function receive(connection, message) {
    if (connection !== port || !message || message.type !== "cookies"
        || Object.keys(message).length !== 2 || !Number.isSafeInteger(message.id)
        || message.id < 1) return;
    if (busy === connection) {
        pending = { connection, message };
        return;
    }
    busy = connection;
    let reply;
    try {
        const cookies = snapshot(await chrome.cookies.getAll({ domain: "youtube.com" }));
        reply = { type: "cookies", id: message.id, cookies };
        if (new TextEncoder().encode(JSON.stringify(reply)).byteLength > MESSAGE_LIMIT) {
            throw new Error("Cookie message too large");
        }
    } catch {
        reply = { type: "error", id: message.id, code: "cookies_unavailable" };
    } finally {
        if (busy === connection) busy = null;
    }
    if (connection === port) {
        try { connection.postMessage(reply); } catch { /* reconnect handles a closed host. */ }
        if (pending && pending.connection === connection) {
            const next = pending.message;
            pending = null;
            void receive(connection, next);
        }
    }
}

function connect() {
    if (port) return;
    let connection;
    try {
        connection = chrome.runtime.connectNative(HOST);
        port = connection;
        connection.onDisconnect.addListener(() => {
            // reading lastError consumes the browser's diagnostic without logging it.
            void chrome.runtime.lastError;
            if (port === connection) port = null;
            if (pending && pending.connection === connection) pending = null;
        });
        connection.onMessage.addListener(message => { void receive(connection, message); });
        connection.postMessage({ type: "hello", version: 1 });
    } catch {
        if (port === connection) port = null;
    }
}

function start() {
    // a periodic alarm also recovers after a native-host crash or machine sleep.
    void chrome.alarms.create(RECONNECT_ALARM, { periodInMinutes: 0.5 });
    connect();
}

chrome.runtime.onStartup.addListener(start);
chrome.runtime.onInstalled.addListener(start);
chrome.alarms.onAlarm.addListener(alarm => {
    if (alarm.name === RECONNECT_ALARM) connect();
});
start();
