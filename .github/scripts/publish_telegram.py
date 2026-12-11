"""Publish Vortex Desktop build packages to a Telegram channel using Pyrofork (MTProto).

Uses Telegram MTProto (api_id + api_hash + bot_token) so desktop installers and
portable archives larger than the 50 MB Bot HTTP API cap upload reliably (up to 2 GB).
"""

import asyncio
import html
import os
import subprocess
import sys
from pathlib import Path

PACKAGE_RULES: list[tuple[str, str, str]] = [
    (
        "windows-msi",
        "Vortex-Windows-x64-*.msi",
        "<b>Windows Installer (.msi):</b> Standard Windows setup",
    ),
    (
        "windows-portable",
        "Vortex-Windows-x64-*-portable.zip",
        "<b>Windows Portable (.zip):</b> Extract and run Vortex.exe",
    ),
    (
        "macos-arm64",
        "Vortex-macOS-arm64-*.dmg",
        "<b>macOS Apple Silicon (arm64):</b> M1 / M2 / M3 / M4 Macs",
    ),
    (
        "macos-x64",
        "Vortex-macOS-x86_64-*.dmg",
        "<b>macOS Intel (x86_64):</b> Intel-based Macs",
    ),
    (
        "linux-deb",
        "Vortex-Linux-x86_64-*.deb",
        "<b>Linux Debian/Ubuntu (.deb):</b> Install via apt or dpkg",
    ),
    (
        "linux-appimage",
        "Vortex-Linux-x86_64-*.AppImage",
        "<b>Linux Universal (.AppImage):</b> chmod +x and run",
    ),
    (
        "linux-rpm",
        "Vortex-Linux-x86_64-*.rpm",
        "<b>Linux Fedora/RHEL (.rpm):</b> Install via dnf or rpm",
    ),
]

MAX_MESSAGE_CHARS = 4096


def parse_chat_id(raw_chat_id: str) -> int | str:
    """Convert numeric chat IDs (-100...) to int and normalize @usernames."""
    cleaned = raw_chat_id.strip()
    lowered = cleaned.lower()
    if "t.me/+" in lowered or "joinchat/" in lowered:
        raise ValueError(
            "Private channels must use the numeric ID (e.g. -1001234567890) in TELEGRAM_CHAT_ID, "
            "not an invite link (t.me/+...)."
        )
    if "t.me/" in lowered:
        handle = cleaned.split("t.me/", 1)[1].strip().strip("/")
        return handle if handle.startswith("@") else f"@{handle}"
    if cleaned.lstrip("-").isdigit():
        return int(cleaned)
    return cleaned


def collect_packages(root: Path = Path("packages")) -> list[tuple[Path, str, str]]:
    """Return ordered list of existing desktop package tuples (path, tag, install_hint)."""
    if not root.is_dir():
        return []

    collected: list[tuple[Path, str, str]] = []
    seen: set[Path] = set()
    for tag, pattern, hint in PACKAGE_RULES:
        for candidate in sorted(root.rglob(pattern)):
            if candidate.is_file() and candidate not in seen:
                seen.add(candidate)
                collected.append((candidate, tag, hint))

    for candidate in sorted(root.rglob("*")):
        if not candidate.is_file() or candidate in seen:
            continue
        if candidate.name.endswith((".msi", ".zip", ".dmg", ".deb", ".AppImage", ".rpm")):
            seen.add(candidate)
            collected.append((candidate, "desktop", f"<b>{html.escape(candidate.name)}</b>"))

    return collected


def format_changelog_line(line: str) -> str:
    """Format one commit subject line as a safe HTML bullet with keyword emoji."""
    cleaned = line.strip()
    if not cleaned:
        return ""
    if cleaned.startswith(("\u2022", "-", "*")):
        cleaned = cleaned.lstrip("\u2022-*").strip()
    if not cleaned:
        return ""

    lowered = cleaned.lower()
    if any(k in lowered for k in ("perf", "speed", "fast", "optimis", "optimiz", "sniffer", "prewarm")):
        emoji = "\u26a1"
    elif any(k in lowered for k in ("fix", "bug", "crash", "error", "resolve")):
        emoji = "\U0001f41b"
    elif any(k in lowered for k in ("feat", "add", "new", "port", "implement", "support")):
        emoji = "\u2728"
    elif any(k in lowered for k in ("ui", "ux", "layout", "theme", "design", "player")):
        emoji = "\U0001f3a8"
    elif any(k in lowered for k in ("ci", "workflow", "gradle", "build", "release", "telegram")):
        emoji = "\U0001f527"
    else:
        emoji = "\u2022"

    if ":" in cleaned:
        prefix, suffix = cleaned.split(":", 1)
        prefix = prefix.strip()
        suffix = suffix.strip()
        if suffix:
            suffix = suffix[0].upper() + suffix[1:]
        return f"\u2022 {emoji} <b>{html.escape(prefix)}:</b> {html.escape(suffix)}"

    cleaned = cleaned[0].upper() + cleaned[1:]
    return f"\u2022 {emoji} {html.escape(cleaned)}"


def get_commit_info() -> tuple[str, str]:
    """Read author name and commit message for HEAD."""
    try:
        author = subprocess.check_output(
            ["git", "log", "-1", "--pretty=format:%an"]
        ).decode("utf-8", errors="replace").strip()
        message = subprocess.check_output(
            ["git", "log", "-1", "--pretty=format:%B"]
        ).decode("utf-8", errors="replace").strip()
        message = "\n".join(line for line in message.splitlines() if line.strip())
    except Exception:
        author = os.environ.get("GITHUB_ACTOR", "Unknown")
        message = "New desktop build"
    return author or "Unknown", message or "New desktop build"


def _truncate_text(text: str, limit: int) -> str:
    if len(text) <= limit:
        return text
    return text[: max(0, limit - 3)].rstrip() + "..."


def _truncate_lines_within_budget(html_lines: list[str], budget: int) -> str:
    kept: list[str] = []
    used = 0
    for line in html_lines:
        if not line:
            continue
        cost = len(line) + (1 if kept else 0)
        if used + cost > budget:
            break
        kept.append(line)
        used += cost
    return "\n".join(kept) if kept else "\u2022 New desktop build"


def build_message_html(
    *,
    version: str,
    version_code: str,
    commit_sha: str,
    commit_author: str,
    commit_message: str,
    packages: list[tuple[Path, str, str]],
    build_results: str = "",
    run_url: str = "",
    changelog_text: str = "",
    is_release: bool = False,
) -> str:
    """Build the Telegram HTML summary post for Vortex Desktop builds."""
    version_label = f"v{html.escape(version)}" if version else "latest"
    build_label = f"{version_label} ({html.escape(version_code)})" if version_code else version_label
    short_hash = html.escape(commit_sha[:7] or "unknown")

    hints_lines = [
        f"\u2022 {hint} ({path.stat().st_size / 1_048_576:.1f} MB)"
        for path, _, hint in packages
    ]
    hints_block = "\n".join(hints_lines)
    results_line = f"Platforms: {html.escape(build_results)}\n" if build_results else ""
    run_line = f'Workflow: <a href="{html.escape(run_url)}">View CI run</a>\n' if run_url else ""

    if is_release:
        raw_lines = [line for line in changelog_text.splitlines() if line.strip()] or [commit_message]
        formatted_lines = [format_changelog_line(line) for line in raw_lines[:15]]
        prefix = (
            f"\U0001f5a5\ufe0f <b>Vortex Desktop {version_label} Release</b> \U0001f5a5\ufe0f\n\n"
            f"Commit by: {html.escape(commit_author)}\n"
            f"Commit hash: #{short_hash}\n"
            f"Build: {build_label}\n"
            f"{results_line}"
            f"{run_line}"
            f"Files: {len(packages)}\n\n"
            f"\U0001f680 <b>What's New:</b>\n"
            f"<blockquote>"
        )
        suffix = (
            f"</blockquote>\n\n"
            f"\U0001f4a1 <b>Packages included:</b>\n"
            f"<blockquote>{hints_block}</blockquote>"
        )
        budget = max(200, MAX_MESSAGE_CHARS - len(prefix) - len(suffix))
        safe_changelog = _truncate_lines_within_budget(formatted_lines, budget)
        return f"{prefix}{safe_changelog}{suffix}"

    extra_lines = [line.strip() for line in changelog_text.splitlines() if line.strip()]
    extra_commits_section = ""
    if len(extra_lines) > 1:
        safe_bullets = [f"\u2022 {html.escape(_truncate_text(line, 180))}" for line in extra_lines[:8]]
        bullets = "\n".join(safe_bullets)
        extra_commits_section = f"\n\U0001f4dd <b>Changes in push:</b>\n<blockquote>{bullets}</blockquote>\n"

    prefix = (
        f"\U0001f5a5\ufe0f <b>Vortex Desktop Build</b> \U0001f5a5\ufe0f\n\n"
        f"Commit by: {html.escape(commit_author)}\n"
        f"Commit message:\n<blockquote>"
    )
    suffix = (
        f"</blockquote>\n"
        f"Commit hash: #{short_hash}\n"
        f"Build: {build_label}\n"
        f"{results_line}"
        f"{run_line}"
        f"Files: {len(packages)}\n"
        f"{extra_commits_section}\n"
        f"\U0001f4a1 <b>Packages included:</b>\n"
        f"<blockquote>{hints_block}</blockquote>"
    )
    budget = max(120, MAX_MESSAGE_CHARS - len(prefix) - len(suffix))
    safe_commit_message = html.escape(_truncate_text(commit_message, min(1200, budget)))
    if len(safe_commit_message) > budget:
        safe_commit_message = safe_commit_message[: max(0, budget - 3)].rsplit("&", 1)[0] + "..."
    return f"{prefix}{safe_commit_message}{suffix}"


def format_caption(path: Path) -> str:
    """Return a concise caption for an uploaded package document."""
    size_mb = path.stat().st_size / 1_048_576
    name = path.name
    if name.endswith(".msi"):
        label = "Windows x64 installer (.msi)"
    elif name.endswith("-portable.zip"):
        label = "Windows x64 portable (.zip)"
    elif "arm64" in name and name.endswith(".dmg"):
        label = "macOS Apple Silicon (arm64)"
    elif name.endswith(".dmg"):
        label = "macOS Intel (x86_64)"
    elif name.endswith(".deb"):
        label = "Linux Debian/Ubuntu (.deb)"
    elif name.endswith(".AppImage"):
        label = "Linux Universal (.AppImage)"
    elif name.endswith(".rpm"):
        label = "Linux Fedora/RHEL (.rpm)"
    else:
        label = "Vortex Desktop"
    return f"{label}\n{name} ({size_mb:.1f} MB)"


async def publish() -> None:
    from pyrogram import Client
    from pyrogram.enums import ParseMode

    api_id = int(os.environ["TELEGRAM_API_ID"])
    api_hash = os.environ["TELEGRAM_API_HASH"]
    bot_token = os.environ["TELEGRAM_BOT_TOKEN"]
    chat_id = parse_chat_id(os.environ["TELEGRAM_CHAT_ID"])
    raw_thread_id = os.environ.get("TELEGRAM_THREAD_ID", "").strip()
    reply_to = int(raw_thread_id) if raw_thread_id.isdigit() else None

    version = os.environ.get("VERSION_NAME", "").strip()
    version_code = os.environ.get("VERSION_CODE", "").strip()
    commit_sha = os.environ.get("COMMIT_SHA", "").strip()
    changelog_text = os.environ.get("CHANGELOG_TEXT", "").strip()
    build_results = os.environ.get("BUILD_RESULTS", "").strip()
    run_url = os.environ.get("RUN_URL", "").strip()
    is_release = os.environ.get("IS_RELEASE", "false").strip().lower() == "true"
    packages_dir = Path(os.environ.get("PACKAGES_DIR", "packages"))

    packages = collect_packages(packages_dir)
    if not packages:
        print(f"ERROR: No desktop build packages found under {packages_dir}", file=sys.stderr)
        sys.exit(1)

    for pkg_path, _, _ in packages:
        size_mb = pkg_path.stat().st_size / 1_048_576
        print(f"Found package: {pkg_path} ({size_mb:.1f} MB)", flush=True)

    commit_author, commit_message = get_commit_info()
    message_html = build_message_html(
        version=version,
        version_code=version_code,
        commit_sha=commit_sha,
        commit_author=commit_author,
        commit_message=commit_message,
        packages=packages,
        build_results=build_results,
        run_url=run_url,
        changelog_text=changelog_text,
        is_release=is_release,
    )

    async with Client(
        name="vortex_desktop_publisher",
        api_id=api_id,
        api_hash=api_hash,
        bot_token=bot_token,
        in_memory=True,
        workers=8,
        max_concurrent_transmissions=4,
        sleep_threshold=60,
    ) as app:
        try:
            resolved_chat = await app.get_chat(chat_id)
            target_chat_id: int | str = resolved_chat.id
            print(f"Resolved channel: {getattr(resolved_chat, 'title', target_chat_id)} ({target_chat_id})", flush=True)
        except Exception as exc:
            print(
                f"ERROR: Could not resolve Telegram channel {chat_id!r}. "
                "Verify the bot is an Admin with Post Messages permission.",
                file=sys.stderr,
            )
            raise exc

        print(f"Sending desktop build summary to {target_chat_id}...", flush=True)
        await app.send_message(
            chat_id=target_chat_id,
            text=message_html,
            parse_mode=ParseMode.HTML,
            reply_to_message_id=reply_to,
            disable_web_page_preview=True,
        )

        for pkg_path, _, _ in packages:
            size_mb = pkg_path.stat().st_size / 1_048_576
            print(f"Uploading {pkg_path.name} ({size_mb:.1f} MB)...", flush=True)
            for attempt in range(1, 4):
                try:
                    await app.send_document(
                        chat_id=target_chat_id,
                        document=str(pkg_path),
                        file_name=pkg_path.name,
                        caption=format_caption(pkg_path),
                        reply_to_message_id=reply_to,
                        force_document=True,
                    )
                    print(f"Uploaded {pkg_path.name}", flush=True)
                    break
                except Exception as exc:
                    print(f"[Attempt {attempt}/3] Failed uploading {pkg_path.name}: {exc}", flush=True)
                    if attempt == 3:
                        raise
                    await asyncio.sleep(5 * attempt)

    print("All Vortex Desktop packages published to Telegram successfully.", flush=True)


if __name__ == "__main__":
    asyncio.run(publish())
