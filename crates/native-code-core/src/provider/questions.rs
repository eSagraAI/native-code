//! The shared question contract and each provider's original reply shape.
use super::*;
use crate::agent::{Question, QuestionItem, QuestionOption};
impl Protocol {
    pub(super) fn question(
        &mut self,
        wire: Value,
        kind: &str,
        request: Value,
        events: &mut Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<(), String> {
        if let Err(error) =
            self.collect_question(wire.clone(), kind, request.clone(), events, stdin)
        {
            events.push(Event::Status(error));
            let question = Question {
                id: wire.to_string(),
                title: String::new(),
                items: Vec::new(),
                auto_resolve_at: None,
            };
            respond(stdin, wire, kind, &request, &question, Decision::Deny)?;
        }
        Ok(())
    }

    fn collect_question(
        &mut self,
        wire: Value,
        kind: &str,
        request: Value,
        events: &mut Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<(), String> {
        let id = wire.to_string();
        let raw = if request["questions"].is_array() {
            &request
        } else {
            request
                .get("input")
                .or_else(|| request.get("params"))
                .or_else(|| request.get("question"))
                .unwrap_or(&request)
        };
        let rows: Vec<Value> = if kind == "pi" {
            vec![
                json!({"id":request["id"],"question":request["title"],"options":request["options"],"allowCustom":request["method"] != "select"}),
            ]
        } else if kind == "acp-elicit" {
            elicitation_rows(raw)?
        } else {
            raw["questions"].as_array().cloned().unwrap_or_default()
        };
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if kind == "codex" && rows.is_empty() {
            return Err("Codex sent an unsupported user-input request.".into());
        }
        for (ix, row) in rows.iter().enumerate() {
            if row["isSecret"] == true {
                return Err("The provider requested secret input, which cannot be collected in the conversation.".into());
            }
            if kind == "codex"
                && (row["id"]
                    .as_str()
                    .is_none_or(|id| id.is_empty() || id.trim() != id)
                    || row["question"].as_str().is_none_or(|q| q.trim().is_empty())
                    || row
                        .get("options")
                        .filter(|v| !v.is_null())
                        .is_some_and(|v| {
                            !v.is_array()
                                || v.as_array().is_some_and(|options| {
                                    options.iter().any(|o| {
                                        o["label"].as_str().is_none_or(|l| l.trim().is_empty())
                                    })
                                })
                        }))
            {
                return Err("Codex sent an unsupported user-input question.".into());
            }
            let Some(prompt) = row["question"]
                .as_str()
                .or_else(|| row["prompt"].as_str())
                .or_else(|| row["text"].as_str())
                .or_else(|| row["header"].as_str())
            else {
                continue;
            };
            let id = row["id"].as_str().map(str::to_owned).unwrap_or_else(|| {
                if kind == "codex" {
                    format!("q{}", ix + 1)
                } else {
                    prompt.to_owned()
                }
            });
            if !seen.insert(id.clone()) {
                return Err("Provider sent duplicate question IDs".into());
            }
            let options: Vec<_> = row["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|option| {
                    let label = option
                        .as_str()
                        .or_else(|| option["label"].as_str())
                        .or_else(|| option["value"].as_str())
                        .or_else(|| option["text"].as_str())
                        .or_else(|| option["id"].as_str())?;
                    Some(QuestionOption {
                        id: option["id"]
                            .as_str()
                            .or_else(|| option["optionId"].as_str())
                            .or_else(|| option["value"].as_str())
                            .map(str::to_owned)
                            .unwrap_or_else(|| label.to_owned()),
                        label: label.into(),
                        description: option["description"]
                            .as_str()
                            .or_else(|| option["detail"].as_str())
                            .unwrap_or("")
                            .into(),
                    })
                })
                .collect();
            let allow_custom = if kind == "codex" || kind == "codex-async" {
                options.is_empty() || row["isOther"] == true
            } else {
                row["custom"]
                    .as_bool()
                    .or_else(|| row["allowCustom"].as_bool())
                    .unwrap_or(kind != "cursor" && kind != "pi")
                    || options.is_empty()
            };
            items.push(QuestionItem {
                id,
                prompt: prompt.into(),
                multiple: row["multiSelect"] == true
                    || row["multiple"] == true
                    || row["allowMultiple"] == true,
                allow_custom,
                options,
            });
        }
        let question = Question {
            id: id.clone(),
            title: request["title"]
                .as_str()
                .or_else(|| {
                    (kind == "acp-elicit")
                        .then(|| request["message"].as_str())
                        .flatten()
                })
                .unwrap_or("The agent has a question")
                .into(),
            items,
            auto_resolve_at: None,
        };
        if question.items.is_empty() {
            return respond(stdin, wire, kind, &request, &question, Decision::Deny);
        }
        self.questions
            .insert(id.clone(), (wire, kind.into(), request, question));
        self.question_order.push_back(id);
        events.extend(self.show_next_question());
        Ok(())
    }

    pub(super) fn show_next_question(&mut self) -> Vec<Event> {
        if self
            .visible_question
            .as_ref()
            .is_some_and(|id| self.questions.contains_key(id))
        {
            return Vec::new();
        }
        self.visible_question = None;
        while let Some(id) = self.question_order.pop_front() {
            let Some((_, kind, request, question)) = self.questions.get_mut(&id) else {
                continue;
            };
            if request["isBlocking"] == false || kind == "codex-async" {
                question.auto_resolve_at = Some(crate::time::now_ms().saturating_add(120_000));
            }
            self.visible_question = Some(id);
            return vec![Event::Question(question.clone())];
        }
        Vec::new()
    }

    pub(super) fn expire_questions(
        &mut self,
        stdin: &mut impl Write,
    ) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        let expired = self.visible_question.as_ref().and_then(|id| {
            self.questions
                .get(id)
                .and_then(|(_, _, _, q)| q.auto_resolve_at)
                .filter(|at| *at <= crate::time::now_ms())
                .map(|_| id.clone())
        });
        if let Some(id) = expired {
            self.respond(
                Control {
                    id: id.clone(),
                    decision: Decision::Deny,
                },
                stdin,
            )?;
            events.push(Event::QuestionResolved(id));
        }
        events.extend(self.show_next_question());
        Ok(events)
    }

    pub(super) fn codex_async_questions(
        &mut self,
        value: &Value,
        events: &mut Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<(), String> {
        let item = &value["params"]["item"];
        if item["type"] != "agentMessage"
            || item["delivery"] != "async"
            || item["questions"].is_null()
        {
            return Ok(());
        }
        let Some(id) = item["id"].as_str() else {
            return Ok(());
        };
        if !self.async_question_items.insert(id.into()) {
            return Ok(());
        }
        let Some(rows) = item["questions"].as_array() else {
            events.push(Event::Status(
                "Codex sent an unsupported async user-input request.".into(),
            ));
            return Ok(());
        };
        let mut questions = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            if row["title"].as_str().is_none_or(|t| t.trim().is_empty())
                || row
                    .get("options")
                    .filter(|v| !v.is_null())
                    .is_some_and(|v| {
                        !v.is_array()
                            || v.as_array().is_some_and(|a| {
                                a.iter()
                                    .any(|o| o.as_str().is_none_or(|t| t.trim().is_empty()))
                            })
                    })
            {
                events.push(Event::Status(
                    "Codex sent an unsupported async user-input question.".into(),
                ));
                return Ok(());
            }
            questions.push(json!({"id":format!("q{}", ix+1),"question":row["title"],"options":row["options"],"isOther":true}));
        }
        self.question(json!(format!("native-async-{id}")), "codex-async",
            json!({"questions":questions,"threadId":self.request.provider_id,"turnId":self.active_turn,"isBlocking":false}), events, stdin)
    }
}

pub(super) fn respond(
    stdin: &mut impl Write,
    wire: Value,
    kind: &str,
    request: &Value,
    question: &Question,
    decision: Decision,
) -> Result<(), String> {
    let answered = matches!(decision, Decision::Answer(_));
    let answers = if let Decision::Answer(answers) = decision {
        answers
    } else {
        Vec::new()
    };
    let pairs = question
        .items
        .iter()
        .enumerate()
        .map(|(ix, q)| (q, answers.get(ix).cloned().unwrap_or_default()));
    let result = match kind {
        "codex" => {
            json!({"answers":pairs.filter(|(_,a)|!a.is_empty()).map(|(q,a)|(q.id.clone(),json!({"answers":a}))).collect::<serde_json::Map<_,_>>()})
        }
        "codex-async" => return Ok(()), // Answers are sent through turn/steer by Protocol::respond.
        "claude" => {
            let mut input = request["input"].clone();
            input["answers"] = pairs
                .map(|(q, a)| (q.prompt.clone(), json!(a.join(", "))))
                .collect::<serde_json::Map<_, _>>()
                .into();
            return write_json(
                stdin,
                json!({"type":"control_response","response":{"subtype":"success","request_id":wire,"response":if answered {json!({"behavior":"allow","updatedInput":input})} else {json!({"behavior":"deny","message":"User skipped the question"})}}}),
            );
        }
        "cursor" => {
            if !answered {
                json!({"outcome":{"outcome":"skipped","reason":"User skipped"}})
            } else {
                json!({"outcome":{"outcome":"answered","answers":pairs.map(|(q,a)|json!({"questionId":q.id,"selectedOptionIds":q.options.iter().filter(|o|a.contains(&o.label)).map(|o|&o.id).collect::<Vec<_>>()})).collect::<Vec<_>>()}})
            }
        }
        "grok" => {
            if !answered {
                json!({"outcome":"skip_interview"})
            } else {
                json!({"outcome":"accepted","answers":pairs.map(|(q,a)|(q.prompt.clone(),if q.multiple {json!(a)} else {json!(a.first().cloned().unwrap_or_default())})).collect::<serde_json::Map<_,_>>()})
            }
        }
        "pi" => {
            return write_json(
                stdin,
                if let Some(value) = answers.first().and_then(|a| a.first()) {
                    json!({"type":"extension_ui_response","id":wire,"value":value})
                } else {
                    json!({"type":"extension_ui_response","id":wire,"cancelled":true})
                },
            );
        }
        "acp-elicit" => {
            if !answered {
                json!({"action":"decline"})
            } else {
                let mut content = serde_json::Map::new();
                for (q, answer) in pairs {
                    let values: Vec<String> = answer
                        .iter()
                        .map(|label| {
                            q.options
                                .iter()
                                .find(|option| option.label == *label)
                                .map(|option| option.id.clone())
                                .unwrap_or_else(|| label.clone())
                        })
                        .collect();
                    if values.is_empty() {
                        continue;
                    }
                    content.insert(
                        q.id.clone(),
                        if q.multiple {
                            json!(values)
                        } else {
                            json!(values[0])
                        },
                    );
                }
                json!({"action":"accept","content":content})
            }
        }
        _ => json!({}),
    };
    write_json(stdin, json!({"jsonrpc":"2.0","id":wire,"result":result}))
}

/// Flatten ACP `elicitation/create` form schemas into the shared question rows.
/// Vibe uses one string (or string-array) property per question with `qN` keys.
fn elicitation_rows(request: &Value) -> Result<Vec<Value>, String> {
    if request["mode"].as_str().is_some_and(|mode| mode != "form") {
        return Err(
            "Mistral Vibe requested an interactive prompt that Native Code does not support."
                .into(),
        );
    }
    let properties = request["requestedSchema"]["properties"]
        .as_object()
        .filter(|properties| !properties.is_empty())
        .ok_or("The provider sent an empty form request.")?;
    let mut entries: Vec<_> = properties.iter().collect();
    entries.sort_by_key(|(key, _)| {
        key.strip_prefix('q')
            .and_then(|number| number.parse::<usize>().ok())
            .map_or((usize::MAX, key.as_str()), |number| (number, ""))
    });
    let mut rows = Vec::with_capacity(entries.len());
    for (key, property) in entries {
        let field_type = property["type"].as_str().unwrap_or("string");
        if !matches!(field_type, "string" | "array") {
            return Err(format!(
                "Mistral Vibe requested an unsupported form field type: {field_type}."
            ));
        }
        let multiple = field_type == "array";
        let option_rows = if multiple {
            property["items"]
                .get("anyOf")
                .or_else(|| property["items"].get("oneOf"))
                .or_else(|| property["items"].get("any_of"))
                .or_else(|| property["items"].get("one_of"))
                .or_else(|| property["items"].get("enum"))
        } else {
            property
                .get("oneOf")
                .or_else(|| property.get("anyOf"))
                .or_else(|| property.get("one_of"))
                .or_else(|| property.get("any_of"))
                .or_else(|| property.get("enum"))
        };
        let options: Vec<Value> = option_rows
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|choice| {
                if let Some(value) = choice.as_str() {
                    return Some(json!({"id": value, "label": value}));
                }
                let value = choice["const"]
                    .as_str()
                    .or_else(|| choice["value"].as_str())?;
                Some(json!({
                    "id": value,
                    "label": choice["title"].as_str().or_else(|| choice["name"].as_str()).unwrap_or(value),
                    "description": choice["description"].as_str().unwrap_or(""),
                }))
            })
            .collect();
        let prompt = property["description"]
            .as_str()
            .or_else(|| property["title"].as_str())
            .filter(|text| !text.trim().is_empty())
            .ok_or("The provider sent a form field without a prompt.")?;
        rows.push(json!({
            "id": key,
            "question": prompt,
            "options": options,
            "multiple": multiple,
            "allowCustom": !multiple || options.is_empty(),
        }));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn protocol(kind: Kind) -> Protocol {
        Protocol::new(Request {
            kind,
            binary: "unused".into(),
            cwd: "/tmp".into(),
            prompt: "Hello".into(),
            provider_id: None,
            model: None,
            settings: Default::default(),
        })
    }
    fn answer(p: &mut Protocol, event: &Event, answers: Vec<Vec<String>>) -> Value {
        let Event::Question(question) = event else {
            panic!("expected question")
        };
        let mut out = Vec::new();
        p.respond(
            Control {
                id: question.id.clone(),
                decision: Decision::Answer(answers),
            },
            &mut out,
        )
        .unwrap();
        serde_json::from_slice(&out).unwrap()
    }
    #[test]
    fn codex_questions_wait_for_answers_and_reply_by_question_id() {
        let mut p = protocol(Kind::Codex);
        let mut out = Vec::new();
        let events = p.frame(json!({"id":"request","method":"item/tool/requestUserInput","params":{"questions":[{"id":"q","question":"Choose","options":[{"label":"A"},{"label":"B"}]}]}}),&mut out).unwrap();
        assert!(out.is_empty());
        let response = answer(&mut p, &events[0], vec![vec!["B".into()]]);
        assert_eq!(response["result"]["answers"]["q"]["answers"], json!(["B"]));
        assert!(p.questions.is_empty());
    }
    #[test]
    fn cursor_answers_keep_opaque_option_ids_and_grok_uses_prompts() {
        for (kind, method) in [
            (Kind::Cursor, "cursor/ask_question"),
            (Kind::Grok, "_x.ai/ask_user_question"),
        ] {
            let mut p = protocol(kind);
            let events = p.frame(json!({"id":99,"method":method,"params":{"questions":[{"id":"q","question":"Choose","options":[{"id":"opaque","label":"A"}]}]}}),&mut Vec::new()).unwrap();
            let response = answer(&mut p, &events[0], vec![vec!["A".into()]]);
            if kind == Kind::Cursor {
                assert_eq!(
                    response["result"]["outcome"]["answers"][0]["selectedOptionIds"],
                    json!(["opaque"])
                );
            } else {
                assert_eq!(response["result"]["answers"]["Choose"], "A");
            }
        }
    }
    #[test]
    fn claude_questions_return_the_original_input_and_typed_answers() {
        let mut p = protocol(Kind::Claude);
        let events = p.frame(json!({"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Name?","options":[]}]}}}),&mut Vec::new()).unwrap();
        let response = answer(&mut p, &events[0], vec![vec!["Native".into()]]);
        assert_eq!(
            response["response"]["response"]["updatedInput"]["answers"]["Name?"],
            "Native"
        );
        assert_eq!(
            response["response"]["response"]["updatedInput"]["questions"][0]["question"],
            "Name?"
        );
    }
    #[test]
    fn omp_extension_questions_and_skips_resolve_the_provider_request() {
        let mut p = protocol(Kind::Omp);
        let events = p.frame(json!({"type":"extension_ui_request","id":"r","method":"select","title":"Which?","options":["First","Second"]}),&mut Vec::new()).unwrap();
        let response = answer(&mut p, &events[0], vec![vec!["Second".into()]]);
        assert_eq!(
            response,
            json!({"type":"extension_ui_response","id":"r","value":"Second"})
        );
    }
    #[test]
    fn vibe_elicitation_forms_reuse_the_question_card_and_reply_with_schema_keys() {
        let mut p = protocol(Kind::MistralVibe);
        let mut out = Vec::new();
        let events = p
            .frame(
                json!({"id":7,"method":"elicitation/create","params":{
                    "message":"User input required","mode":"form","sessionId":"s","toolCallId":"t",
                    "requestedSchema":{"type":"object","properties":{
                        "q1":{"type":"array","title":"Targets","description":"Pick targets","items":{"anyOf":[{"const":"build","title":"Build"},{"const":"test","title":"Test (Recommended)"}]}},
                        "q0":{"type":"string","title":"Mode","description":"Choose a mode","oneOf":[{"const":"fast","title":"Fast"},{"const":"safe","title":"Safe"}]}
                    },"required":["q0","q1"]}
                }}),
                &mut out,
            )
            .unwrap();
        let Event::Question(question) = &events[0] else {
            panic!("expected question")
        };
        assert_eq!(question.items.len(), 2);
        assert_eq!(question.items[0].id, "q0");
        assert!(!question.items[0].multiple);
        assert_eq!(question.items[0].options[1].id, "safe");
        assert_eq!(question.items[1].id, "q1");
        assert!(question.items[1].multiple);
        assert_eq!(question.items[1].options[1].label, "Test (Recommended)");
        let response = answer(
            &mut p,
            &events[0],
            vec![
                vec!["Safe".into()],
                vec!["Build".into(), "Test (Recommended)".into()],
            ],
        );
        assert_eq!(response["result"]["action"], "accept");
        assert_eq!(
            response["result"]["content"],
            json!({"q0":"safe","q1":["build","test"]})
        );
        let mut p = protocol(Kind::MistralVibe);
        let events = p
            .frame(
                json!({"id":8,"method":"elicitation/create","params":{
                    "message":"User input required","mode":"form",
                    "requestedSchema":{"type":"object","properties":{"q0":{"type":"string","description":"Name?"}}}
                }}),
                &mut Vec::new(),
            )
            .unwrap();
        let response = answer(&mut p, &events[0], vec![vec!["Native".into()]]);
        assert_eq!(response["result"]["content"], json!({"q0":"Native"}));
        let mut p = protocol(Kind::MistralVibe);
        let events = p
            .frame(
                json!({"id":9,"method":"elicitation/create","params":{
                    "message":"User input required","mode":"form",
                    "requestedSchema":{"type":"object","properties":{"q0":{"type":"string","description":"Name?"}}}
                }}),
                &mut Vec::new(),
            )
            .unwrap();
        let Event::Question(question) = &events[0] else {
            panic!("expected question")
        };
        let mut out = Vec::new();
        p.respond(
            Control {
                id: question.id.clone(),
                decision: Decision::Deny,
            },
            &mut out,
        )
        .unwrap();
        let response: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(response["result"]["action"], "decline");
    }
    #[test]
    fn secret_and_duplicate_questions_are_rejected() {
        for rows in [
            json!([{"id":"q","question":"Secret?","isSecret":true}]),
            json!([{"id":"q","question":"A?"},{"id":"q","question":"B?"}]),
        ] {
            let mut p = protocol(Kind::Codex);
            let mut out = Vec::new();
            let events = p.frame(json!({"id":1,"method":"item/tool/requestUserInput","params":{"questions":rows}}), &mut out).unwrap();
            assert!(events.iter().any(|event| matches!(event, Event::Status(_))));
            assert!(!events
                .iter()
                .any(|event| matches!(event, Event::Question(_) | Event::Done)));
            let response: Value = serde_json::from_slice(&out).unwrap();
            assert_eq!(response["id"], 1);
            assert_eq!(response["result"]["answers"], json!({}));
            assert!(p.questions.is_empty());
            assert!(!p.done);
        }
    }
}
