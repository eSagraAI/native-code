//! What this chat contributes to "Needs you", and the answers it takes back.
//! `ask_user` and Vault requests are not here: their brokers list them.

use super::*;
use native_code_core::agent::Question;

impl Conversation {
    /// The provider's open permission requests and questions.
    pub(crate) fn needs_you_inputs(&self, cx: &gpui::App) -> (Vec<Approval>, Vec<Question>) {
        (
            self.approvals.iter().cloned().collect(),
            self.questions
                .iter()
                .map(|(card, _)| card.read(cx).request().clone())
                .collect(),
        )
    }

    /// Sends the answers of the queued question `id`, or with none skips it.
    /// The card above the composer and the inbox both come through here.
    pub(crate) fn answer_question(
        &mut self,
        id: &str,
        answers: Option<Vec<Vec<String>>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self
            .questions
            .iter()
            .position(|(card, _)| card.read(cx).id() == id)
        else {
            return false;
        };
        let before = self.needs_approval();
        let decision = answers.map_or(Decision::Deny, Decision::Answer);
        if self.controls.as_ref().is_none_or(|controls| {
            controls
                .send(Control {
                    id: id.to_owned(),
                    decision,
                })
                .is_err()
        }) {
            self.status = "The provider is no longer waiting for this answer".into();
            cx.notify();
            return false;
        }
        if let Some((card, _)) = self.questions.remove(index)
            && index == 0
        {
            self.question_overlay.release(card, cx);
        }
        self.status = if !self.approvals.is_empty() {
            "Waiting for approval"
        } else if !self.questions.is_empty() {
            "Waiting for your answer"
        } else {
            "Working…"
        }
        .into();
        if before != self.needs_approval() || !self.questions.is_empty() {
            cx.emit(SessionChanged);
        }
        cx.notify();
        true
    }

    /// Stops a timed question from resolving itself while it is answered.
    pub(crate) fn keep_question_open(&mut self, id: &str, cx: &mut Context<Self>) {
        let card = self
            .questions
            .iter()
            .find(|(card, _)| card.read(cx).id() == id)
            .map(|(card, _)| card.clone());
        if let Some(card) = card {
            card.update(cx, |card, cx| card.keep_open(cx));
        }
    }
}

#[cfg(test)]
impl Conversation {
    /// Test seam: a provider asking for `approvals` and `questions`, and the
    /// channel its answers arrive on.
    pub(crate) fn seed_provider_requests(
        &mut self,
        approvals: Vec<Approval>,
        questions: Vec<Question>,
        cx: &mut Context<Self>,
    ) -> std::sync::mpsc::Receiver<Control> {
        let (controls, received) = std::sync::mpsc::channel();
        self.controls = Some(controls);
        self.approvals.extend(approvals);
        for request in questions {
            let card = cx.new(|cx| crate::questions::QuestionCard::new(request, cx));
            self.questions.push_back((card, Vec::new()));
        }
        cx.emit(SessionChanged);
        cx.notify();
        received
    }
}
