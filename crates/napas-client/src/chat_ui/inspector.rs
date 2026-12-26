//! Link inspector: every web link opens here first, not in the browser.

use makepad_widgets::*;
use napas_core::links;

use super::{open_link, overlays::Modal};
use crate::{App, link_worker};

impl App {
    /// Shows what `link` is before anything opens it.
    pub(crate) fn inspect_link(&mut self, cx: &mut Cx, link: &str) {
        self.chat.link_hops = None;
        self.open_modal(cx, Modal::Link(link.to_owned()));
    }

    /// The final address: the chain's end once unwound, else the link itself.
    fn link_target(&self, link: &str) -> String {
        match &self.chat.link_hops {
            Some(Ok(hops)) => hops.last().map_or_else(|| link.to_owned(), |hop| hop.url.clone()),
            _ => link.to_owned(),
        }
    }

    /// The modal's text for `link`.
    pub(crate) fn link_report(&self, link: &str) -> String {
        let mut text = format!("Адрес: {link}\n");
        describe(&mut text, link);
        match &self.chat.link_hops {
            None => text += "\nПереходы не проверены: «Раскрутить» узнает, куда ссылка ведёт на самом деле, не открывая страницу.",
            Some(Err(error)) => text += &format!("\n{error}"),
            Some(Ok(hops)) => {
                text += &format!("\nПереходы ({}):\n", hops.len().saturating_sub(1));
                for (index, hop) in hops.iter().enumerate() {
                    let status = if hop.status == 0 { "…слишком много".to_owned() } else { hop.status.to_string() };
                    text += &format!("{}. [{status}] {}\n", index + 1, hop.url);
                }
                let target = self.link_target(link);
                if target != link {
                    text += &format!("\nНа самом деле ведёт на: {}\n", links::host(&target).unwrap_or_default());
                    describe(&mut text, &target);
                }
            }
        }
        text
    }

    pub(crate) fn inspector_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(Modal::Link(link)) = &self.chat.modal else { return false };
        let link = link.clone();
        if self.ui.button(cx, ids!(link_unwind)).clicked(actions) {
            self.chat.link_hops = Some(Err("Раскручиваю переходы…".into()));
            link_worker::unwind(link, self.persona_passport().proxy, self.chat.link_incoming.sender());
            self.render_overlays(cx);
            return true;
        }
        let target = self.link_target(&link);
        if self.ui.button(cx, ids!(link_open_clean)).clicked(actions) {
            self.close_modal(cx);
            open_link(cx, &links::clean(&target));
            return true;
        }
        if self.ui.button(cx, ids!(link_open)).clicked(actions) {
            self.close_modal(cx);
            open_link(cx, &link);
            return true;
        }
        if self.ui.button(cx, ids!(link_board)).clicked(actions) {
            // Without its answer the report is only a hint about the button of this window.
            let known = matches!(self.chat.link_hops, Some(Ok(_)));
            let report = if known { self.link_report(&link) } else { String::new() };
            self.close_modal(cx);
            self.pin_link(cx, &link, &links::clean(&target), report.trim());
            return true;
        }
        if self.ui.button(cx, ids!(link_copy)).clicked(actions) {
            cx.copy_to_clipboard(&links::clean(&target));
            self.status(cx, "Очищенная ссылка скопирована");
            return true;
        }
        false
    }

    pub(crate) fn drain_link_inspector(&mut self, cx: &mut Cx) {
        while let Ok(unwound) = self.chat.link_incoming.try_recv() {
            if matches!(&self.chat.modal, Some(Modal::Link(link)) if *link == unwound.link) {
                self.chat.link_hops = Some(unwound.result);
                self.render_overlays(cx);
            }
        }
    }
}

/// Domain, warnings and the tracker-free form of `link`.
fn describe(text: &mut String, link: &str) {
    if let Some(host) = links::host(link) {
        *text += &format!("Домен: {host}\n");
    }
    for warning in links::warnings(link) {
        *text += &format!("⚠ {warning}\n");
    }
    let clean = links::clean(link);
    if clean != link {
        *text += &format!("Без трекеров: {clean}\n");
    }
}
