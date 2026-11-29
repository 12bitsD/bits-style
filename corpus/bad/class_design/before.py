class HandlerRegistry:
    handlers = []

    def register(self, handler) -> None:
        self.handlers.append(handler)


class UserProfile:
    def __init__(self, name: str, email: str) -> None:
        self._name = name
        self._email = email

    def get_name(self) -> str:
        return self._name

    def set_name(self, value: str) -> None:
        self._name = value

    def get_email(self) -> str:
        return self._email


class InvoiceService:
    def compute_total(self, items: list, tax_rate: float) -> float:
        subtotal = 0.0
        for item in items:
            subtotal += item.price * item.qty
        taxed = subtotal * (1.0 + tax_rate)
        return round(taxed, 2)


class Worker:
    def __init__(self, url: str) -> None:
        self.url = url
        self.connect()


def settle_order(order, now: str, amount: int) -> None:
    order.status = "paid"
    order.paid_at = now
    order.total = amount


def count_rows(ctx) -> int:
    return ctx.app.state.db.conn.count()
