# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Основное руководство по проекту (архитектура, инварианты, команды, работа с `sources/`) лежит в `AGENTS.md` и подключается целиком:

@AGENTS.md

## Дополнения

- Toolchain закреплён в `rust-toolchain.toml` (Rust 1.100.1). Минимальная версия в манифесте — 1.98. Сборка `napas-discord/transport` (BoringSSL) требует Git, CMake, NASM и libclang (`LIBCLANG_PATH`, если bindgen не находит DLL).
- Один тест: `cargo test --locked -p <crate> <имя_теста>`, например `cargo test --locked -p napas-client admins_moderate_other_people`. Интеграционный файл: `cargo test --locked -p napas-discord --test loopback`.
- Поток данных: Makepad UI → ограниченная mpsc-очередь → воркер/`ServiceAdapter` на Tokio → сеть/`StorageEngine` → `ToUISender<Response>` + `SignalToUI` → UI. Подробности по транспорту и `EventBus` — в разделе 3 `AGENTS.md`.
- Интерфейс сейчас на русском: новые строки UI пиши на нём же, чтобы не смешивать языки.
- Цвета, шкала шрифтов, отступы, скругления и иконки UI — в `DESIGN.md`; новые виджеты берут значения оттуда.
