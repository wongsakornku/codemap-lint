from fastapi import FastAPI

app = FastAPI()

type UserId = int


def is_valid() -> bool:
    return True


def inspect_value(x):
    match x:
        case mod.Item(consts.KIND) if is_valid():
            return True
    return False


def handle_group():
    try:
        return 1
    except* ValueError:
        def nested():
            return 2
        return nested()


@app.get("/api/py/items/{item_id}")
def get_item(item_id: UserId):
    uid = item_id
    return {"label": f"{f'item-{uid}'}"}
