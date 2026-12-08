# SPDX-License-Identifier: GPL-3.0-only
"""Posts the desktop packages to a Telegram channel.

Uses Telegram's MTProto API (api_id + api_hash from my.telegram.org) logged in as a bot, so
files up to 2 GB can be sent instead of the Bot HTTP API's 50 MB. The bot must be an admin of
the channel that can post messages.

Environment: TELEGRAM_API_ID, TELEGRAM_API_HASH, TELEGRAM_BOT_TOKEN, TELEGRAM_CHAT_ID
(@channelname or the numeric -100… id), and optionally HEADER, the first message's text.
Arguments: the files to send, in order.
"""

import asyncio
import os
import sys
from pathlib import Path

from telethon import TelegramClient
from telethon.sessions import StringSession
from telethon.tl.types import InputPeerChannel, PeerChannel

CAPTIONS = [
    ("Setup", "Windows installer"),
    ("portable", "Windows portable (zip)"),
    ("macos-arm64", "macOS Apple silicon"),
    ("macos-x64", "macOS Intel"),
    ("linux", "Linux x64"),
]


def caption(path: Path) -> str:
    label = next((text for key, text in CAPTIONS if key in path.name), path.name)
    return f"{label}\n{path.name} · {path.stat().st_size / 1_048_576:.1f} MB"


async def chat_entity(client: TelegramClient, chat: str):
    if chat.startswith("-100") and chat[4:].isdigit():
        channel = int(chat[4:])
        try:
            return await client.get_entity(PeerChannel(channel))
        except ValueError:
            # Bots may address a channel they belong to without its access hash.
            return InputPeerChannel(channel, 0)
    return await client.get_entity(int(chat) if chat.lstrip("-").isdigit() else chat)


async def main(files: list[Path]) -> None:
    client = TelegramClient(
        StringSession(), int(os.environ["TELEGRAM_API_ID"]), os.environ["TELEGRAM_API_HASH"]
    )
    await client.start(bot_token=os.environ["TELEGRAM_BOT_TOKEN"])
    async with client:
        chat = await chat_entity(client, os.environ["TELEGRAM_CHAT_ID"].strip())
        header = os.environ.get("HEADER", "").strip()
        if header:
            await client.send_message(chat, header, link_preview=False)
        for path in files:
            last = -1

            def progress(sent: int, total: int, name: str = path.name) -> None:
                nonlocal last
                step = sent * 10 // max(total, 1)
                if step != last:
                    last = step
                    print(f"{name}: {step * 10}%", flush=True)

            await client.send_file(
                chat, path, caption=caption(path), force_document=True, progress_callback=progress
            )
            print(f"Sent {path.name}", flush=True)


if __name__ == "__main__":
    paths = [Path(arg) for arg in sys.argv[1:]]
    if not paths:
        sys.exit("No files to send.")
    asyncio.run(main(paths))
