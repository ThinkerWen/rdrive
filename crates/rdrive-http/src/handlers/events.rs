use crate::*;

#[derive(Deserialize)]
pub(crate) struct EventsQuery {
    after: Option<i64>,
}

pub(crate) async fn server_events(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<EventsQuery>,
) -> ApiResult<Response> {
    let token = session_token(&headers)?;
    let user = state.service.authenticate_session(&token).await?;
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok());
    let after = match last_event_id.or(query.after) {
        Some(after) => after.max(0),
        None => state.service.latest_event_seq(&user.id).await?,
    };
    let service = Arc::clone(&state.service);
    let owner_id = user.id;
    let stream = stream::unfold(
        (service, owner_id, token, after),
        |(service, owner_id, token, cursor)| async move {
            loop {
                let batch = service.events_after(&owner_id, cursor, 1).await;
                if !matches!(service.session_active(&owner_id, &token).await, Ok(true)) {
                    return None;
                }
                match batch {
                    Ok(events) => {
                        if let Some(event) = events.into_iter().next() {
                            let data =
                                serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
                            let sse = Event::default().id(event.seq.to_string()).data(data);
                            return Some((
                                Ok::<Event, Infallible>(sse),
                                (service, owner_id, token, event.seq),
                            ));
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "读取实时事件失败");
                    }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        },
    );
    let mut response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response();
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}
