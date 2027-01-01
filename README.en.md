# Sioni Mail Studio

[Deutsch](README.md) · **English**

**[Download installer (EXE)](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Setup_Windows_x64.exe)** · **[Portable ZIP](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Portable_x64.zip)** · [Source package](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Quellcode.zip) · [SHA-256](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/SHA256SUMS.txt)

[![Version 2.9.1](https://img.shields.io/badge/Version-2.9.1-1469b8)](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/tag/v2.9.1) ![Windows x64](https://img.shields.io/badge/Windows-x64-155399) ![Languages](https://img.shields.io/badge/Languages-6-087966) ![Portable ZIP](https://img.shields.io/badge/Portable-ZIP-087966) [![MIT](https://img.shields.io/badge/License-MIT-6450ad)](LICENSE) [![Downloads](https://img.shields.io/github/downloads/Inekai-de/Sioni-Mail-Studio/total?color=1469b8)](https://github.com/Inekai-de/Sioni-Mail-Studio/releases)

Manage several IMAP and POP3 accounts, calendars, contacts, attachments, tasks and notes in a single Windows app. Sioni Mail Studio is a free email client written in Rust, without AI features.

**6 interface languages**  
Deutsch · English · Español · Français · Italiano · Português

![Two inboxes, colour-coded favourites and an open message](screenshots/posteingang.png)

## New in 2.9.1

Startup update notices stay visible. Stable updates can install automatically after a manual download even when test releases are enabled. The folder selector is hidden by default and can be enabled in the display settings.

## New in 2.9

- Edit the times of multiple local appointments together, optionally change the original when creating follow-up dates, and keep suggested times in drafts.
- Combine up to four inbox searches, navigate matching groups and page through large mailboxes faster.
- Filter read receipt requests by account and decision. Review overdue messages, schedule several emails for a specific day and check newsletter activity after unsubscribing.
- Skip duplicate PDFs, check page totals, export filtered EML copies and attach multiple contact cards.
- Filter task columns and review update checks, including the version started after an installation.

## New in 2.8

- Edit a single appointment directly from its day in month view. Follow-up dates keep the chosen times and duration.
- Review receipt requests and decisions, set local titles, control thread notifications and combine search and formatting rules.
- Manage delayed mail, track newsletter and recall reports, print PDFs from multiple emails, export an EML copy with selected attachments removed and share vCards.
- Suggest available times, respect working days and holidays, manage local tasks on a board and inspect update history. Hold Shift on launch or pass --diagnose for a temporary diagnostic session.

## New in 2.7.1

- Centered the selection arrow without resizing the control.
- Optional update checks run on every startup. Enable automatic download and immediate installation separately. The app waits for pending work and dialogs. Windows may require approval.
- Receipt requests are shown on incoming mail when headers are available. Fetching and previewing never queue a read receipt. Sending one requires explicit confirmation. Legacy requests and mismatched recipients remain blocked.

## New in 2.7

- Switch between all folders, unread folders and recently active folders. Combine individual folders, archives and sent mail in search profiles. Search local headers by Delivered-To or Message-ID.
- Print selected text or selected pages of PDF attachments, reorder files and omit the cover email.
- Select a photo, retain both notes, exclude false duplicate pairs and undo up to ten local contact merges.
- Choose the start of the week, display ISO week numbers and schedule local tasks relative to the due date or completion.
- Sort storage statistics, inspect a folder, page through large messages and compare custom archive thresholds.

## New in 2.6

- Select a day or filter the selection by read and follow-up status. Group unread messages first and search by recipient role or address book membership.
- Print conversations or include local PDF attachments. Inspect PDF indexing issues and retry individual files.
- Archive an original after sending a reply, compare duplicate local contacts, plan today's tasks and set travel reminders.
- Preview mailbox volumes for three age ranges and organize new archives by month.

## New in 2.5.1

Shift-click selects a continuous range across day groups. Ctrl+Shift-click adds a range to the current selection.

## New in 2.5

Searchable message actions, configurable GitHub downloads and installation, attachment versions, mail merge checks and per-option meeting locations. The user interface remains primarily German.

## New in 2.4

Search groups in your inbox, custom attachment types, per-date meeting times and places, individual mail-merge drafts with files, and resumable offline checks. The user interface remains primarily German.

## Install or update

- **Installer** installs Mail Studio or updates an existing installation. Microsoft Edge WebView2 is required.
- **Portable ZIP** is for a new portable installation. Extract everything into a writable folder and run `SioniMailStudio.exe`.
- **[Portable update](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Portable_Update_x64.exe)** updates an existing portable folder. Back up your entire profile and check that you can restore it first.

The Windows packages are unsigned. The installer was tested under Wine. Testing on Windows 11 with WebView2 and antivirus software is still pending.

## Everyday use

Filter unread mail, highlight senders and keep favourites separate from the current selection. Search for attachments by filename or sender, then narrow the results by file type, date, size or account.

![Attachment search and filters](screenshots/anhaenge.png)

Double-click an event in the month view to edit it. For irregular meetings you can add individual follow-up dates. Create tasks from messages, manage contacts and keep private notes alongside your inbox.

![Monthly calendar and daily agenda](screenshots/kalender.png)

<details>
<summary>Edit an appointment</summary>

![Appointment details](screenshots/termin.png)

</details>

## Updates

Under **Settings → General → Updates**, choose **Check now**. Versions 2.3.1 and earlier require a one-time manual upgrade. Later updates use the signed GitHub catalog. The app checks the metadata, size and SHA-256 digest. By default each step requires confirmation. You can enable automatic download and installation separately for stable releases. Startup checks are optional.

![Manual update check and preferences](screenshots/updates.png)

Screenshots use fictional data in a Chromium test environment.

## Build and support

Download the full source package above. It includes local Cargo packages, images, PDF.js, licenses and Windows runtime files missing from GitHub’s automatically generated archives. Install Rust for `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools, the Windows SDK and Inno Setup 7 for the installer. Extract the package, apply any changes to `src` or `ui`, then run `make_onedir.cmd` or `make_installer.cmd` beside `Cargo.toml`.

Chris Dimperl maintains this personal project. Original code and documentation use the [MIT license](LICENSE). [Third-party components](THIRD_PARTY_NOTICES.md) retain their licenses. Include Windows and app versions and steps to reproduce when reporting bugs. Remove personal data and [report security issues privately](SECURITY.md).

[Getting started in German](ERSTE_SCHRITTE.md) · [Change log](CHANGELOG.md)

## More from Sioni

[Sioni](https://sioni.de/) · [Forum](https://forum.sioni.de/) · [Sioni Windows Toolkit Pro](https://github.com/Inekai-de/Sioni-Windows-Toolkit-Pro) · [Sioni Song Studio](https://github.com/Inekai-de/Sioni-Song-Studio)
