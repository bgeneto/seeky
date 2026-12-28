# SPEC-0013-R32 / ADR-0042 / D-0156: the publish-assets runner stages every
# manifest file from committed pack recipes and refuses any byte the manifest
# does not pin. Hermetic: the fetcher is faked; no network, no model file.
import hashlib
import json
from pathlib import Path

import pytest

from seeky_model_export import stage_pack
from seeky_model_export.stage_pack import StageError, stage

REPO = Path(__file__).resolve().parents[3]
RECIPES = REPO / "tools" / "model-export" / "recipes"
STABLE = REPO / "crates" / "seeky-provision" / "manifests" / "stable.json"

UPSTREAM = b"upstream tokenizer bytes"
UPSTREAM_URL = "https://example.invalid/rev/tokenizer.json"


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _fake_fetch(table: dict[str, bytes]):
    def fetch(url: str, destination: Path) -> None:
        destination.write_bytes(table[url])

    return fetch


def _setup(tmp_path: Path, *, pinned: bytes = UPSTREAM, recipe_text: bytes = b"licence\n"):
    recipes = tmp_path / "recipes"
    recipe = recipes / "demo"
    recipe.mkdir(parents=True)
    (recipe / "LICENSE.txt").write_bytes(recipe_text)
    (recipe / "pack.json").write_text(
        json.dumps(
            {
                "asset": "embed/demo/1",
                "files": [
                    {"path": "licenses/demo/LICENSE.txt", "from": {"recipe": "LICENSE.txt"}},
                    {
                        "path": "models/demo/1/tokenizer.json",
                        "from": {"url": UPSTREAM_URL, "sha256": _sha(UPSTREAM)},
                    },
                ],
            }
        ),
        encoding="utf-8",
    )
    manifest = tmp_path / "manifest.json"
    manifest.write_text(
        json.dumps(
            {
                "assets": [
                    {
                        "id": "embed/demo/1",
                        "files": [
                            {
                                "path": "licenses/demo/LICENSE.txt",
                                "bytes": len(b"licence\n"),
                                "sha256": _sha(b"licence\n"),
                            },
                            {
                                "path": "models/demo/1/tokenizer.json",
                                "bytes": len(UPSTREAM),
                                "sha256": _sha(UPSTREAM),
                            },
                        ],
                    }
                ]
            }
        ),
        encoding="utf-8",
    )
    return manifest, recipes, _fake_fetch({UPSTREAM_URL: pinned})


def test_stages_every_manifest_file_at_its_manifest_path(tmp_path):
    manifest, recipes, fetch = _setup(tmp_path)
    out = tmp_path / "out"
    staged = stage(manifest, recipes, out, fetch)
    assert staged == ["licenses/demo/LICENSE.txt", "models/demo/1/tokenizer.json"]
    assert (out / "licenses" / "demo" / "LICENSE.txt").read_bytes() == b"licence\n"
    assert (out / "models" / "demo" / "1" / "tokenizer.json").read_bytes() == UPSTREAM


def test_wheel_member_is_extracted_at_the_manifest_path(tmp_path):
    # SPEC-0013-R39–R40: the WebGPU plugin comes from a pinned wheel member.
    import io
    import zipfile

    plugin = b"synthetic webgpu plugin"
    wheel = io.BytesIO()
    with zipfile.ZipFile(wheel, "w") as archive:
        archive.writestr("onnxruntime_ep_webgpu/plugin.dll", plugin)
        archive.writestr("onnxruntime_ep_webgpu/README.md", b"ignore me")
    wheel_bytes = wheel.getvalue()
    url = "https://example.invalid/ep-webgpu.whl"
    path = "ep/webgpu/0.6.0/plugin.dll"

    recipes = tmp_path / "recipes" / "webgpu"
    recipes.mkdir(parents=True)
    (recipes / "pack.json").write_text(
        json.dumps(
            {
                "asset": "ep/webgpu/0.6.0",
                "files": [
                    {
                        "path": path,
                        "from": {
                            "wheel_member": {
                                "url": url,
                                "sha256": _sha(wheel_bytes),
                                "member": "onnxruntime_ep_webgpu/plugin.dll",
                            }
                        },
                    }
                ],
            }
        ),
        encoding="utf-8",
    )
    manifest = tmp_path / "manifest.json"
    manifest.write_text(
        json.dumps(
            {
                "assets": [
                    {
                        "id": "ep/webgpu/0.6.0",
                        "files": [
                            {"path": path, "bytes": len(plugin), "sha256": _sha(plugin)}
                        ],
                    }
                ]
            }
        ),
        encoding="utf-8",
    )
    out = tmp_path / "out"
    assert stage(manifest, recipes.parent, out, _fake_fetch({url: wheel_bytes})) == [path]
    assert (out / path).read_bytes() == plugin


def test_upstream_bytes_that_differ_from_the_recipe_pin_are_refused(tmp_path):
    manifest, recipes, fetch = _setup(tmp_path, pinned=b"moved upstream")
    with pytest.raises(StageError, match="recipe pins"):
        stage(manifest, recipes, tmp_path / "out", fetch)


def test_a_rebuilt_file_that_differs_from_the_manifest_is_refused_and_removed(tmp_path):
    manifest, recipes, fetch = _setup(tmp_path, recipe_text=b"edited licence\n")
    out = tmp_path / "out"
    with pytest.raises(StageError, match="manifest pins"):
        stage(manifest, recipes, out, fetch)
    assert not (out / "licenses" / "demo" / "LICENSE.txt").exists()


def test_an_asset_without_a_pack_recipe_is_refused(tmp_path):
    manifest, _, fetch = _setup(tmp_path)
    empty = tmp_path / "no-recipes"
    empty.mkdir()
    with pytest.raises(StageError, match="no pack recipe for asset embed/demo/1"):
        stage(manifest, empty, tmp_path / "out", fetch)


def test_a_manifest_file_the_recipe_does_not_source_is_refused(tmp_path):
    manifest, recipes, fetch = _setup(tmp_path)
    data = json.loads(manifest.read_text(encoding="utf-8"))
    data["assets"][0]["files"].append({"path": "models/demo/1/extra.bin", "bytes": 1, "sha256": "00"})
    manifest.write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(StageError, match="no source for this file"):
        stage(manifest, recipes, tmp_path / "out", fetch)


@pytest.mark.parametrize("path", ["../escape.txt", "/abs.txt", "a/./b", "C:/x", "a\\b", ""])
def test_paths_that_escape_the_staging_directory_are_refused(tmp_path, path):
    manifest, recipes, fetch = _setup(tmp_path)
    data = json.loads(manifest.read_text(encoding="utf-8"))
    data["assets"][0]["files"][0]["path"] = path
    manifest.write_text(json.dumps(data), encoding="utf-8")
    pack = json.loads((recipes / "demo" / "pack.json").read_text(encoding="utf-8"))
    pack["files"][0]["path"] = path
    (recipes / "demo" / "pack.json").write_text(json.dumps(pack), encoding="utf-8")
    with pytest.raises(StageError):
        stage(manifest, recipes, tmp_path / "out", fetch)


def test_plain_http_sources_are_refused(tmp_path):
    manifest, recipes, _ = _setup(tmp_path)
    pack_path = recipes / "demo" / "pack.json"
    pack = json.loads(pack_path.read_text(encoding="utf-8"))
    pack["files"][1]["from"]["url"] = "http://example.invalid/tokenizer.json"
    pack_path.write_text(json.dumps(pack), encoding="utf-8")
    with pytest.raises(StageError, match="HTTPS"):
        stage(manifest, recipes, tmp_path / "out", _fake_fetch({}))


def test_the_cli_reports_a_refusal_without_a_traceback(tmp_path, capsys):
    manifest, _, _ = _setup(tmp_path)
    empty = tmp_path / "none"
    empty.mkdir()
    code = stage_pack.main(
        ["--manifest", str(manifest), "--recipes", str(empty), "--out", str(tmp_path / "o")]
    )
    assert code == 1
    assert "no pack recipe" in capsys.readouterr().err


def test_every_stable_manifest_file_has_a_pinned_recipe_source():
    manifest = json.loads(STABLE.read_text(encoding="utf-8"))
    recipes = stage_pack._load_recipes(RECIPES)
    asset_ids = {asset["id"] for asset in manifest["assets"]}
    assert set(stage_pack.MANUAL_ASSETS) <= asset_ids, (
        "a manual asset left the manifest; remove it from MANUAL_ASSETS"
    )
    for asset in manifest["assets"]:
        if asset["id"] in stage_pack.MANUAL_ASSETS:
            assert stage_pack.MANUAL_ASSETS[asset["id"]].strip()
            continue
        recipe_dir, pack = recipes[asset["id"]]
        sources = {entry["path"]: entry["from"] for entry in pack["files"]}
        assert set(sources) == {file["path"] for file in asset["files"]}
        for file in asset["files"]:
            source = sources[file["path"]]
            if "recipe" in source:
                committed = (recipe_dir / source["recipe"]).read_bytes()
                assert _sha(committed) == file["sha256"], file["path"]
            elif "url" in source:
                assert source["url"].startswith("https://")
                assert source["sha256"] == file["sha256"], file["path"]
            elif "wheel_member" in source:
                # SPEC-0013-R39: a pinned PyPI wheel member, not an archive.
                wheel = source["wheel_member"]
                assert wheel["url"].startswith("https://files.pythonhosted.org/")
                assert len(wheel["sha256"]) == 64
                assert wheel["member"]
                assert ".." not in wheel["member"].split("/")
            else:
                # A rebuilt graph: the source is pinned here, the result by the manifest.
                built = source.get("wrap_published") or source["dequantize_published"]
                assert built["url"].startswith("https://")
                assert len(built["sha256"]) == 64


def test_webgpu_recipes_carry_the_platform_files_and_notices():
    # SPEC-0013-R39-R40: the packs ship exactly the host plugin files, the MIT
    # licence, and the upstream third-party notices. Source-built Seeky packs
    # have no wheel recipe but must expose the same file roles.
    manifest = json.loads(STABLE.read_text(encoding="utf-8"))
    recipes = stage_pack._load_recipes(RECIPES)
    packs = [asset for asset in manifest["assets"] if asset["id"].startswith("ep/webgpu/")]
    assert [asset["id"] for asset in packs] == [
        "ep/webgpu/0.6.0-seeky.1-linux-x64",
        "ep/webgpu/0.6.0-macos-arm64",
        "ep/webgpu/0.6.0-seeky.2-windows-x64",
    ]
    for asset in packs:
        if asset["id"] in stage_pack.MANUAL_ASSETS:
            paths = {file["path"] for file in asset["files"]}
        else:
            _, pack = recipes[asset["id"]]
            paths = {entry["path"] for entry in pack["files"]}
        assert any(path.endswith("LICENSE.txt") for path in paths)
        assert any(path.endswith("SEEKY-NOTICE.txt") for path in paths)
        assert any(path.endswith("ThirdPartyNotices.txt") for path in paths)
        if asset["id"].endswith("windows-x64"):
            assert any(path.endswith("onnxruntime_providers_webgpu.dll") for path in paths)
            assert any(path.endswith("dxcompiler.dll") for path in paths)
            assert any(path.endswith("D3D12Core.dll") for path in paths)
        if asset["id"].endswith("linux-x64"):
            assert any(path.endswith("libonnxruntime_providers_webgpu.so") for path in paths)
            assert not any("vulkan" in path for path in paths)
        if asset["id"].endswith("macos-arm64"):
            assert any(path.endswith("libonnxruntime_providers_webgpu.dylib") for path in paths)


def test_webgpu_pack_notice_names_dawn_dxc():
    # SPEC-0013-R39 inspection: the pack notice names every redistributed
    # component, not just the upstream wheel's Dawn entry.
    notice = (
        RECIPES / "webgpu-ep-windows-x64" / "SEEKY-NOTICE.txt"
    ).read_text(encoding="utf-8")
    for needle in ("ONNX Runtime", "Dawn", "DXC", "Agility SDK"):
        assert needle in notice, needle


def test_manual_assets_are_explicit():
    # Source-built WebGPU packs and the pre-existing rerank model have no
    # wheel/url recipe; the allowlist is narrow and each entry says why.
    assert set(stage_pack.MANUAL_ASSETS) == {
        "ep/webgpu/0.6.0-seeky.1-linux-x64",
        "ep/webgpu/0.6.0-seeky.2-windows-x64",
        "rerank/hs-rerank-1/6bc7caf4",
    }
    for _, reason in stage_pack.MANUAL_ASSETS.items():
        assert "pinned" in reason
        assert reason.strip()


def test_stage_refuses_a_manual_asset_with_instructions(tmp_path):
    manifest = tmp_path / "stable.json"
    manifest.write_text(
        json.dumps(
            {
                "assets": [
                    {"id": "ep/webgpu/0.6.0-seeky.1-linux-x64", "files": []}
                ]
            }
        ),
        encoding="utf-8",
    )
    with pytest.raises(StageError, match="no automated recipe"):
        stage(manifest, tmp_path / "recipes", tmp_path / "out", _fake_fetch({}))


def test_linux_stock_and_adapter_notices_are_distinct():
    # The stock recipe still stages the upstream wheel, so its notice must not
    # claim the adapter export; the source-built asset uses the adapter notice.
    stock = (
        RECIPES / "webgpu-ep-linux-x64" / "SEEKY-NOTICE.txt"
    ).read_text(encoding="utf-8")
    adapter = (
        RECIPES / "webgpu-ep-linux-x64" / "ADAPTER-SELECTION-NOTICE.txt"
    ).read_text(encoding="utf-8")
    assert "adapter-selection patch" not in stock
    assert "SeekyWebGpuEnumerateAdaptersV1" in adapter
    assert "adapter-selection patch" in adapter


def test_linux_adapter_asset_pins_the_adapter_notice():
    manifest = json.loads(STABLE.read_text(encoding="utf-8"))
    asset = next(
        asset
        for asset in manifest["assets"]
        if asset["id"] == "ep/webgpu/0.6.0-seeky.1-linux-x64"
    )
    notice_path = asset["license"]["notice_file"]
    file = next(file for file in asset["files"] if file["path"] == notice_path)
    adapter = (
        RECIPES / "webgpu-ep-linux-x64" / "ADAPTER-SELECTION-NOTICE.txt"
    ).read_bytes()
    assert file["bytes"] == len(adapter)
    assert file["sha256"] == _sha(adapter)


INT8_URL = "https://example.invalid/rev/model.onnx"
INT8_PACK_PATH = "ocr/demo/model.onnx"


def _int8_graph(read_by: str = "DequantizeLinear") -> bytes:
    """A made-up graph with an INT8 weight and a quantized activation."""
    onnx = pytest.importorskip("onnx")
    np = pytest.importorskip("numpy")
    from onnx import TensorProto, helper, numpy_helper

    def weight(name, value, dtype):
        return numpy_helper.from_array(np.asarray(value, dtype=dtype), name)

    def value(name):
        return helper.make_tensor_value_info(name, TensorProto.FLOAT, [2, 2])

    second = ["xq", "s", "z"] if read_by == "DequantizeLinear" else ["xq"]
    nodes = [
        helper.make_node("QuantizeLinear", ["x", "s", "z"], ["xq"]),
        helper.make_node(read_by, second, ["xd"]),
        helper.make_node("DequantizeLinear", ["w_q", "w_s"], ["w"], axis=1),
        helper.make_node("MatMul", ["xd", "w"], ["y"]),
    ]
    weights = [
        weight("s", 0.5, np.float32),
        weight("z", 0, np.int8),
        weight("w_q", [[1, -2], [3, 4]], np.int8),
        weight("w_s", [0.25, 0.5], np.float32),
    ]
    graph = helper.make_graph(nodes, "demo", [value("x")], [value("y")], initializer=weights)
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 17)], ir_version=8)
    return model.SerializeToString()


def _setup_int8(tmp_path: Path, upstream: bytes, pinned: bytes, result: bytes):
    recipes = tmp_path / "recipes" / "demo"
    recipes.mkdir(parents=True)
    source = {"dequantize_published": {"url": INT8_URL, "sha256": _sha(pinned)}}
    (recipes / "pack.json").write_text(
        json.dumps({"asset": "ocr/demo/1", "files": [{"path": INT8_PACK_PATH, "from": source}]}),
        encoding="utf-8",
    )
    file = {"path": INT8_PACK_PATH, "bytes": len(result), "sha256": _sha(result)}
    manifest = tmp_path / "manifest.json"
    manifest.write_text(
        json.dumps({"assets": [{"id": "ocr/demo/1", "files": [file]}]}), encoding="utf-8"
    )
    return manifest, recipes.parent, _fake_fetch({INT8_URL: upstream})


def _fp32_form(tmp_path: Path, int8: bytes) -> bytes:
    from seeky_model_export.dequantize_published import convert

    (tmp_path / "int8.onnx").write_bytes(int8)
    convert(tmp_path / "int8.onnx", tmp_path / "fp32.onnx")
    return (tmp_path / "fp32.onnx").read_bytes()


def test_a_published_int8_graph_is_staged_in_fp32_with_the_same_bytes_each_time(tmp_path):
    int8 = _int8_graph()
    onnx = pytest.importorskip("onnx")
    manifest, recipes, fetch = _setup_int8(tmp_path, int8, int8, _fp32_form(tmp_path, int8))
    for out in ("first", "second"):
        assert stage(manifest, recipes, tmp_path / out, fetch) == [INT8_PACK_PATH]
    first = (tmp_path / "first" / INT8_PACK_PATH).read_bytes()
    assert first == (tmp_path / "second" / INT8_PACK_PATH).read_bytes()
    graph = onnx.load_from_string(first).graph
    assert [node.op_type for node in graph.node] == ["MatMul"]
    assert {weight.data_type for weight in graph.initializer} == {onnx.TensorProto.FLOAT}


def test_an_int8_source_with_another_hash_is_refused(tmp_path):
    manifest, recipes, fetch = _setup_int8(tmp_path, b"moved upstream", b"pinned", b"unused")
    with pytest.raises(StageError, match="recipe pins"):
        stage(manifest, recipes, tmp_path / "out", fetch)
    assert not (tmp_path / "out" / INT8_PACK_PATH).exists()


def test_a_graph_that_the_conversion_does_not_support_is_refused(tmp_path):
    # Another node than its dequantization reads the quantized value.
    int8 = _int8_graph(read_by="Identity")
    manifest, recipes, fetch = _setup_int8(tmp_path, int8, int8, b"unused")
    with pytest.raises(StageError, match=f"{INT8_PACK_PATH}: a quantized value is read by"):
        stage(manifest, recipes, tmp_path / "out", fetch)
    assert not (tmp_path / "out" / INT8_PACK_PATH).exists()


# A release gets all the files of its manifest. The files of the release before,
# named by their SHA-256, serve those that did not change.
MANUAL_ID = "rerank/hs-rerank-1/6bc7caf4"
MANUAL_FILES = {"models/demo/model.onnx": b"graph", "models/demo/LICENSE": b"licence"}


def _manual_manifest(tmp_path: Path) -> Path:
    files = [
        {"path": path, "bytes": len(data), "sha256": _sha(data)}
        for path, data in MANUAL_FILES.items()
    ]
    manifest = tmp_path / "manifest.json"
    manifest.write_text(
        json.dumps({"assets": [{"id": MANUAL_ID, "files": files}]}), encoding="utf-8"
    )
    return manifest


def _published(tmp_path: Path, *files: bytes) -> Path:
    folder = tmp_path / "published"
    folder.mkdir()
    for data in files:
        (folder / _sha(data)).write_bytes(data)
    return folder


def test_a_manual_asset_is_staged_when_all_its_files_are_published(tmp_path, capsys):
    folder = _published(tmp_path, *MANUAL_FILES.values())
    out = tmp_path / "out"
    code = stage_pack.main(
        [
            "--manifest",
            str(_manual_manifest(tmp_path)),
            "--recipes",
            str(tmp_path / "recipes"),
            "--out",
            str(out),
            "--reuse",
            str(folder),
        ]
    )
    assert code == 0
    for path, data in MANUAL_FILES.items():
        assert (out / path).read_bytes() == data
    assert f"{MANUAL_ID}: 2 reused, 0 built" in capsys.readouterr().out


def test_a_manual_asset_with_one_file_that_is_not_published_is_refused(tmp_path):
    folder = _published(tmp_path, b"graph")
    with pytest.raises(StageError, match="no automated recipe"):
        stage(
            _manual_manifest(tmp_path),
            tmp_path / "recipes",
            tmp_path / "out",
            _fake_fetch({}),
            reuse=folder,
        )
    assert not list((tmp_path / "out").rglob("*"))


@pytest.mark.parametrize("wrong", [b"GRAPH", b"a longer graph"])
def test_a_published_file_with_other_content_is_refused(tmp_path, wrong):
    folder = _published(tmp_path, *MANUAL_FILES.values())
    (folder / _sha(b"graph")).write_bytes(wrong)
    with pytest.raises(StageError, match="reused"):
        stage(
            _manual_manifest(tmp_path),
            tmp_path / "recipes",
            tmp_path / "out",
            _fake_fetch({}),
            reuse=folder,
        )
    assert not (tmp_path / "out" / "models" / "demo" / "model.onnx").exists()


def test_published_and_built_files_can_be_mixed(tmp_path, capsys):
    manifest, recipes, _ = _setup(tmp_path)
    folder = _published(tmp_path, UPSTREAM)
    # Nothing can be fetched: the upstream file has to come from the folder.
    staged = stage(manifest, recipes, tmp_path / "out", _fake_fetch({}), reuse=folder)
    assert staged == ["licenses/demo/LICENSE.txt", "models/demo/1/tokenizer.json"]
    assert (tmp_path / "out" / "models/demo/1/tokenizer.json").read_bytes() == UPSTREAM
    assert "embed/demo/1: 1 reused, 1 built" in capsys.readouterr().out
