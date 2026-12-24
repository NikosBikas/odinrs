# OdinRS

## Platform
web

Desktop app (native Rust, egui) for macOS, Linux and Windows, plus a command line. One device at a time.

## Users
People restoring or modifying a Samsung phone or tablet: Android modders who know Odin by heart, and people
doing it for the first time, often because the device won't start. (Confirmed by the owner.)

## Purpose
Write Samsung firmware to a device in Download Mode without Windows. Full firmware and restoring a single
partition matter equally. (Confirmed.)

## What makes it different
It checks everything before writing, shows exactly what goes where, and never says it succeeded when it didn't.

## Personality
Odin's familiar look and feel with a modern, friendly design, so old and new users both feel at home. (Confirmed.)

## Must not become
A copy of dated grey Odin, a wizard with too many steps, or something plain and generic. (Confirmed.)

## Constraints
- A wrong write can permanently damage a device. State and consequences are never ambiguous.
- Writing the bootloader and erasing data each need their own explicit consent.
- Download Mode accepts one connection, so going back must not lose it.
- Not affiliated with Samsung. No Samsung logos or artwork.
- Everything works with the keyboard, and colour is never the only signal.
