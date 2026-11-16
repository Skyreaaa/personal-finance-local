"""Conservative, local-only transaction email parser.

Unknown emails are NOT imported. This does not pretend to support all Livin' by Mandiri formats.
"""
import re
from typing import Any

AMOUNT = re.compile(r"(?:Rp\s*|IDR\s*)([\d.,]+)", re.IGNORECASE)


def parse_transaction(subject: str, body: str) -> dict[str, Any] | None:
    content = f"{subject}\n{body}"
    if not re.search(r"transaksi|transaction|transfer|pembayaran|payment|qris", content, re.I):
        return None
    amount_match = AMOUNT.search(content)
    if not amount_match:
        return None
    raw = amount_match.group(1)
    cleaned = re.sub(r"[.,]", "", raw.split(",")[0] if raw.count(",") == 1 and len(raw.split(",")[-1]) == 2 else raw)
    try:
        amount = int(cleaned)
    except ValueError:
        return None
    if amount <= 0:
        return None
    lower = content.casefold()
    if any(t in lower for t in ["gagal", "failed", "dibatalkan", "cancelled", "otp", "kode verifikasi"]):
        return None
    incoming = bool(re.search(r"dana masuk|received|kredit|credited", lower))
    method = "QRIS" if "qris" in lower else "Transfer" if "transfer" in lower else "Unknown"
    recipient = re.search(r"(?:penerima|merchant|recipient|kepada|to)\s*[:\-]\s*([^\n\r]+)", body, re.I)
    name = recipient.group(1).strip()[:100] if recipient else "Unknown merchant"
    return {"amount": amount, "kind": "income" if incoming else "expense", "method": method,
            "merchant": name, "category": "Income" if incoming else "Uncategorized",
            "needs_review": not incoming, "description": subject[:200]}
