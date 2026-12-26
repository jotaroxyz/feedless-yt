use super::FeedError;
use crate::data::model::{
    parse_iso_duration, valid_channel_id, Profile, Subscription, Video, VideoMetadata,
};
use crate::platform::{logging, net};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};

fn auth_get(
    client: &Client,
    access_token: &str,
    operation: &'static str,
    endpoint: &str,
    params: &[(&str, String)],
) -> Result<serde_json::Value, FeedError> {
    client
        .get(endpoint)
        .bearer_auth(access_token)
        .query(params)
        .send()
        .map_err(|error| {
            logging::warn(format!(
                "data api request failed operation={operation} stage=send {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })?
        .error_for_status()
        .map_err(|error| {
            logging::warn(format!(
                "data api request failed operation={operation} stage=status {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })?
        .json()
        .map_err(|error| {
            logging::warn(format!(
                "data api request failed operation={operation} stage=parse {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })
}

pub(crate) fn fetch_profile(client: &Client, access_token: &str) -> Result<Profile, FeedError> {
    let data = auth_get(
        client,
        access_token,
        "profile",
        "https://www.googleapis.com/youtube/v3/channels",
        &[("part", "snippet".into()), ("mine", "true".into())],
    )?;
    Ok(profile_from_response(&data))
}

fn profile_from_response(data: &serde_json::Value) -> Profile {
    let snippet = &data["items"][0]["snippet"];
    Profile {
        name: snippet["title"].as_str().unwrap_or("YouTube").to_owned(),
        photo_url: snippet["thumbnails"]["default"]["url"]
            .as_str()
            .map(str::to_owned),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionsPage {
    #[serde(default, deserialize_with = "subscription_items")]
    items: Option<Vec<SubscriptionItem>>,
    page_info: Option<SubscriptionPageInfo>,
    next_page_token: Option<String>,
}

fn subscription_items<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Vec<SubscriptionItem>>, D::Error> {
    Vec::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionPageInfo {
    total_results: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionResource {
    channel_id: Option<String>,
}

#[derive(Deserialize)]
struct SubscriptionThumbnail {
    url: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionSnippet {
    resource_id: Option<SubscriptionResource>,
    title: Option<String>,
    description: Option<String>,
    #[serde(default)]
    thumbnails: HashMap<String, SubscriptionThumbnail>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubscriptionItem {
    #[serde(default)]
    snippet: SubscriptionSnippet,
    content_details: Option<SubscriptionResource>,
}

fn subscription_object<'a>(
    value: &'a serde_json::Value,
    context: &'static str,
) -> Result<&'a serde_json::Map<String, serde_json::Value>, FeedError> {
    value.as_object().ok_or_else(|| {
        logging::warn(format!(
            "subscriptions response invalid reason=shape context={context}"
        ));
        FeedError::SubscriptionsShape
    })
}

fn parse_subscriptions_page(value: serde_json::Value) -> Result<SubscriptionsPage, FeedError> {
    let data = subscription_object(&value, "root")?;
    if let Some(info) = data.get("pageInfo").filter(|info| !info.is_null()) {
        subscription_object(info, "page_info")?;
    }
    if let Some(items) = data.get("items").and_then(serde_json::Value::as_array) {
        for item in items {
            let item = subscription_object(item, "item")?;
            if let Some(details) = item
                .get("contentDetails")
                .filter(|details| !details.is_null())
            {
                subscription_object(details, "content_details")?;
            }
            if let Some(snippet) = item.get("snippet") {
                let snippet = subscription_object(snippet, "snippet")?;
                if let Some(resource) = snippet
                    .get("resourceId")
                    .filter(|resource| !resource.is_null())
                {
                    subscription_object(resource, "resource_id")?;
                }
                if let Some(thumbnails) = snippet.get("thumbnails") {
                    for thumbnail in subscription_object(thumbnails, "thumbnails")?.values() {
                        subscription_object(thumbnail, "thumbnail")?;
                    }
                }
            }
        }
    }
    serde_json::from_value(value).map_err(|error| {
        logging::warn(format!(
            "subscriptions response invalid reason=deserialize {}",
            logging::json_error(&error)
        ));
        FeedError::SubscriptionsInvalid
    })
}

pub(crate) fn fetch_subscriptions(
    client: &Client,
    access_token: &str,
) -> Result<Vec<Subscription>, FeedError> {
    fetch_subscriptions_with(|params| {
        auth_get(
            client,
            access_token,
            "subscriptions",
            "https://www.googleapis.com/youtube/v3/subscriptions",
            params,
        )
    })
}

pub(crate) fn fetch_subscriptions_with(
    mut fetch: impl FnMut(&[(&str, String)]) -> Result<serde_json::Value, FeedError>,
) -> Result<Vec<Subscription>, FeedError> {
    let mut result = Vec::new();
    let mut page: Option<String> = None;
    let mut seen = HashSet::new();
    loop {
        let mut params = vec![
            ("part", "snippet,contentDetails".into()),
            ("mine", "true".into()),
            ("maxResults", "50".into()),
            (
                "fields",
                "nextPageToken,pageInfo(totalResults),items".into(),
            ),
        ];
        if let Some(token) = &page {
            params.push(("pageToken", token.clone()));
        }
        let data = parse_subscriptions_page(fetch(&params)?)?;
        let items = match data.items {
            Some(items) => items,
            None if data.page_info.and_then(|info| info.total_results) == Some(0)
                && data.next_page_token.is_none() =>
            {
                Vec::new()
            }
            None => {
                logging::warn("subscriptions response invalid reason=missing_items");
                return Err(FeedError::SubscriptionsMissingItems);
            }
        };
        for item in items {
            let resource = item.snippet.resource_id.and_then(|id| id.channel_id);
            let content = item.content_details.and_then(|id| id.channel_id);
            if resource
                .iter()
                .chain(content.iter())
                .any(|id| !valid_channel_id(id))
            {
                logging::warn("subscriptions response invalid reason=invalid_channel_id");
                return Err(FeedError::SubscriptionInvalidChannelId);
            }
            let channel_id = resource.or(content).ok_or_else(|| {
                logging::warn("subscriptions response invalid reason=missing_channel_id");
                FeedError::SubscriptionMissingChannelId
            })?;
            result.push(Subscription {
                channel_id,
                title: item
                    .snippet
                    .title
                    .unwrap_or_else(|| "Untitled channel".into()),
                description: item.snippet.description.unwrap_or_default(),
                thumbnail_url: item
                    .snippet
                    .thumbnails
                    .get("default")
                    .and_then(|image| image.url.clone()),
            });
        }
        let Some(next) = data.next_page_token else {
            break;
        };
        if next.trim().is_empty() {
            logging::warn("subscriptions response invalid reason=empty_page_token");
            return Err(FeedError::SubscriptionsPageToken);
        }
        if !seen.insert(next.clone()) {
            logging::warn("subscriptions response invalid reason=repeated_page_token");
            return Err(FeedError::SubscriptionsPageToken);
        }
        page = Some(next);
    }
    Ok(result)
}

pub(crate) fn fetch_video_metadata(
    client: &Client,
    access_token: &str,
    videos: &[Video],
    cancelled: &AtomicBool,
) -> Result<Vec<VideoMetadata>, FeedError> {
    fetch_video_metadata_with(videos, cancelled, |params| {
        auth_get(
            client,
            access_token,
            "video_metadata",
            "https://www.googleapis.com/youtube/v3/videos",
            params,
        )
    })
}

fn fetch_video_metadata_with(
    videos: &[Video],
    cancelled: &AtomicBool,
    mut request: impl FnMut(&[(&str, String)]) -> Result<serde_json::Value, FeedError>,
) -> Result<Vec<VideoMetadata>, FeedError> {
    let mut result = Vec::new();
    for batch in videos.chunks(50) {
        if cancelled.load(Ordering::Relaxed) {
            return Err(FeedError::MetadataCancelled);
        }
        let data = request(&[
            ("part", "contentDetails,statistics".into()),
            (
                "id",
                batch
                    .iter()
                    .map(|video| video.video_id.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            ("maxResults", "50".into()),
        ])?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(FeedError::MetadataCancelled);
        }
        if let Some(items) = data["items"].as_array() {
            for item in items {
                let Some(video_id) = item["id"].as_str() else {
                    continue;
                };
                result.push(VideoMetadata {
                    video_id: video_id.to_owned(),
                    duration: item["contentDetails"]["duration"]
                        .as_str()
                        .and_then(parse_iso_duration),
                    view_count: item["statistics"]["viewCount"]
                        .as_str()
                        .and_then(|value| value.parse().ok()),
                });
            }
        }
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(FeedError::MetadataCancelled);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{fetch_subscriptions_with, fetch_video_metadata_with, profile_from_response};
    use crate::data::model::Video;
    use crate::feed::FeedError;
    use chrono::{DateTime, Utc};
    use std::{sync::atomic::AtomicBool, sync::atomic::Ordering};

    fn synthetic_video(title: &str) -> Video {
        Video {
            video_id: "Abc_-012345".into(),
            channel_id: "channel-a".into(),
            title: title.into(),
            channel_title: "Example channel".into(),
            published_at: DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            thumbnail_url: None,
            duration: None,
            view_count: None,
        }
    }

    #[test]
    fn subscriptions_accept_only_explicit_empty_responses() {
        for value in [
            serde_json::json!({"items": []}),
            serde_json::json!({"pageInfo": {"totalResults": 0}}),
        ] {
            assert!(fetch_subscriptions_with(|_| Ok(value.clone()))
                .unwrap()
                .is_empty());
        }
        for value in [
            serde_json::json!({}),
            serde_json::Value::Null,
            serde_json::json!([]),
            serde_json::json!([[], null, null]),
            serde_json::json!({"items": null}),
            serde_json::json!({"items": {}}),
            serde_json::json!({"items": "wrong"}),
            serde_json::json!({"pageInfo": {"totalResults": 1}}),
            serde_json::json!({"pageInfo": {"totalResults": "0"}}),
            serde_json::json!({"pageInfo": [0]}),
            serde_json::json!({"pageInfo": {"totalResults": 0}, "nextPageToken": "next"}),
            serde_json::json!({"items": [], "nextPageToken": 7}),
        ] {
            assert!(
                fetch_subscriptions_with(|_| Ok(value.clone())).is_err(),
                "accepted {value}"
            );
        }
    }

    #[test]
    fn subscriptions_validate_item_shapes_ids_and_display_defaults() {
        for item in [
            serde_json::Value::Null,
            serde_json::json!("wrong"),
            serde_json::json!([{"resourceId": {"channelId": "id"}}, null]),
            serde_json::json!({}),
            serde_json::json!({"snippet": null}),
            serde_json::json!({"snippet": {"resourceId": {"channelId": 7}}}),
            serde_json::json!({"snippet": {"resourceId": {"channelId": ""}}}),
            serde_json::json!({"snippet": {"resourceId": ["id"]}}),
            serde_json::json!({"contentDetails": ["id"]}),
            serde_json::json!({"snippet": [{"channelId": "id"}, null, null, {}]}),
            serde_json::json!({"contentDetails": {"channelId": "id"}, "snippet": {"thumbnails": {"default": ["url"]}}}),
            serde_json::json!({"contentDetails": {"channelId": " \t\n"}}),
            serde_json::json!({"contentDetails": {"channelId": "id"}, "snippet": {"title": []}}),
            serde_json::json!({"contentDetails": {"channelId": "id"}, "snippet": {"thumbnails": []}}),
        ] {
            assert!(
                fetch_subscriptions_with(|_| Ok(serde_json::json!({"items": [item]}))).is_err(),
                "accepted {item}"
            );
        }
        for id in [
            "", " \t\n", "bad id", " id", "id ", "bad/id", "café", "频道",
        ] {
            for item in [
                serde_json::json!({"snippet": {"resourceId": {"channelId": id}}, "contentDetails": {"channelId": "valid"}}),
                serde_json::json!({"snippet": {"resourceId": {"channelId": "valid"}}, "contentDetails": {"channelId": id}}),
            ] {
                assert!(
                    fetch_subscriptions_with(|_| Ok(serde_json::json!({"items": [item]}))).is_err(),
                    "accepted {item}"
                );
            }
        }
        for id in ["a", "Z9", "-", "_", "aB0-_"] {
            let items = fetch_subscriptions_with(|_| {
                Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": id}}]}))
            })
            .unwrap();
            assert_eq!(items[0].channel_id, id);
        }
        let items = fetch_subscriptions_with(|_| Ok(serde_json::json!({"items": [
            {"contentDetails": {"channelId": "short"}},
            {"snippet": {"resourceId": {"channelId": "primary"}, "title": "Channel", "description": "Description", "thumbnails": {"default": {"url": "default"}, "high": {"url": "high"}}}, "contentDetails": {"channelId": "fallback"}}
        ]}))).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].channel_id, "short");
        assert_eq!(items[0].title, "Untitled channel");
        assert!(items[0].description.is_empty());
        assert!(items[0].thumbnail_url.is_none());
        assert_eq!(items[1].channel_id, "primary");
        assert_eq!(items[1].title, "Channel");
        assert_eq!(items[1].description, "Description");
        assert_eq!(items[1].thumbnail_url.as_deref(), Some("default"));
    }

    #[test]
    fn subscriptions_paginate_and_reject_later_errors_and_token_cycles() {
        let mut calls = 0;
        let items = fetch_subscriptions_with(|params| {
            assert!(params.iter().any(|(key, value)| *key == "fields" && value.contains("pageInfo(totalResults)")));
            let token = params.iter().find(|(key, _)| *key == "pageToken").map(|(_, value)| value.as_str());
            calls += 1;
            match calls {
                1 => { assert_eq!(token, None); Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": "a"}}], "nextPageToken": "second"})) }
                2 => { assert_eq!(token, Some("second")); Ok(serde_json::json!({"items": [{"contentDetails": {"channelId": "b"}}]})) }
                _ => panic!("extra page"),
            }
        }).unwrap();
        assert_eq!(calls, 2);
        assert_eq!(
            items
                .iter()
                .map(|item| item.channel_id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        for malformed in [false, true] {
            let mut calls = 0;
            let result = fetch_subscriptions_with(|_| {
                calls += 1;
                if calls == 1 {
                    Ok(
                        serde_json::json!({"items": [{"contentDetails": {"channelId": "a"}}], "nextPageToken": "second"}),
                    )
                } else if malformed {
                    Ok(serde_json::json!({"items": [{}]}))
                } else {
                    Err(FeedError::SubscriptionsMissingItems)
                }
            });
            assert!(result.is_err());
            assert_eq!(calls, 2);
        }
        for tokens in [vec!["a", "a"], vec!["a", "b", "a"], vec![""]] {
            let mut calls = 0;
            let result = fetch_subscriptions_with(|_| {
                let token = tokens.get(calls).expect("cycle must stop requests");
                calls += 1;
                Ok(serde_json::json!({"items": [], "nextPageToken": token}))
            });
            assert!(result.is_err());
            assert_eq!(calls, tokens.len());
        }
    }

    #[test]
    fn metadata_batches_101_videos_and_parses_responses() {
        let videos: Vec<_> = (0..101)
            .map(|index| {
                let mut video = synthetic_video("batch");
                video.video_id = format!("{index:011}");
                video
            })
            .collect();
        let cancellation = AtomicBool::new(false);
        let mut batch_sizes = Vec::new();
        let metadata = fetch_video_metadata_with(&videos, &cancellation, |params| {
            assert_eq!(params[0], ("part", "contentDetails,statistics".into()));
            assert_eq!(params[2], ("maxResults", "50".into()));
            let ids = params[1].1.split(',').collect::<Vec<_>>();
            batch_sizes.push(ids.len());
            assert!(ids.len() <= 50);
            Ok(serde_json::json!({
                "items": ids.iter().map(|id| serde_json::json!({
                    "id": id,
                    "contentDetails": {"duration": "PT1M2S"},
                    "statistics": {"viewCount": "1234"}
                })).collect::<Vec<_>>()
            }))
        })
        .unwrap();
        assert_eq!(batch_sizes, [50, 50, 1]);
        assert_eq!(metadata.len(), 101);
        assert_eq!(metadata[0].video_id, "00000000000");
        assert_eq!(metadata[0].duration, Some(62));
        assert_eq!(metadata[0].view_count, Some(1234));
    }

    #[test]
    fn metadata_cancellation_stops_after_in_flight_batch() {
        let videos: Vec<_> = (0..101)
            .map(|index| {
                let mut video = synthetic_video("batch");
                video.video_id = format!("{index:011}");
                video
            })
            .collect();
        let cancellation = AtomicBool::new(false);
        let mut requests = 0;
        let result = fetch_video_metadata_with(&videos, &cancellation, |_| {
            requests += 1;
            cancellation.store(true, Ordering::Relaxed);
            Ok(serde_json::json!({"items": []}))
        });
        assert!(result.is_err());
        assert_eq!(requests, 1);
    }

    #[test]
    fn profile_uses_channel_photo_and_missing_metadata_falls_back() {
        let profile = profile_from_response(&serde_json::json!({
            "items": [{ "snippet": {
                "title": "Example Channel",
                "thumbnails": {"default": {"url": "https://example.com/avatar.png"}}
            }}]
        }));
        assert_eq!(profile.name, "Example Channel");
        assert_eq!(
            profile.photo_url.as_deref(),
            Some("https://example.com/avatar.png")
        );
        let fallback = profile_from_response(&serde_json::json!({"items": []}));
        assert_eq!(fallback.name, "YouTube");
        assert!(fallback.photo_url.is_none());
    }
}
