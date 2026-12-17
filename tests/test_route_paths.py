"""Tests for the URL templates shared by framework adapters and client parsers."""
from code_map.frameworks.common import normalize_api_path
from tests.helpers import FakeRepoTestCase


class RoutePathTests(FakeRepoTestCase):
    def test_node_and_go_route_templates(self) -> None:
        paths = {
            "/api/items/:item-id": "/api/items/{}",
            "/api/items/:id?": "/api/items/{}",
            "/api/items/:id?/history": "/api/items/{}/history",
            "/api/items/:id?detail=1": "/api/items/{}",
            "/api/items/:id??detail=1": "/api/items/{}",
            "/api/files/*": "/api/files/{}",
            "/api/files/*filepath": "/api/files/{}",
            "/api/items/{{ .ID }}": "/api/items/{}",
            "/api/items/{id:[0-9]+}": "/api/items/{}",
            "http://localhost:3000/api/items/:id": "http://localhost:3000/api/items/{}",
            "http://localhost:3000/api/items": "http://localhost:3000/api/items",
            "/api/files/star*literal/?q=1": "/api/files/star*literal",
            "/api/items/${id}${qs}": "/api/items/{}",
            "/api/items/[...slug]": "/api/items/{}",
            "/api/items/<int:id>": "/api/items/{}",
            "/": "/",
        }
        for path, expected in paths.items():
            with self.subTest(path=path):
                self.assertEqual(normalize_api_path(path), expected)
