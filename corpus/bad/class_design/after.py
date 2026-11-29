from dataclasses import dataclass


class HandlerRegistry:
    def __init__(self) -> None:
        self.handlers: list = []

    def register(self, handler) -> None:
        self.handlers.append(handler)


@dataclass(frozen=True)
class UserProfile:
    name: str
    email: str


def compute_invoice_total(items: list, tax_rate: float) -> float:
    subtotal = 0.0
    for item in items:
        subtotal += item.price * item.qty
    taxed = subtotal * (1.0 + tax_rate)
    return round(taxed, 2)


class Worker:
    def __init__(self, url: str) -> None:
        self.url = url

    @classmethod
    def open(cls, url: str) -> "Worker":
        worker = cls(url)
        worker.connect()
        return worker

    def connect(self) -> None:
        pass


class Order:
    status: str
    paid_at: str | None
    total: int

    def mark_paid(self, now: str, amount: int) -> None:
        self.status = "paid"
        self.paid_at = now
        self.total = amount


def settle_order(order: Order, now: str, amount: int) -> None:
    order.mark_paid(now, amount)


def count_rows(conn) -> int:
    return conn.count()
