"""Run inside Fusion on a disposable benchmark design only."""

import adsk.cam
import adsk.core
import adsk.fusion


def fixture(root, cam, name, rings, stock):
    def pt(x, y):
        return adsk.core.Point3D.create(x / 10, y / 10, 0)

    def prism(loops, depth, body=None):
        sketch = root.sketches.add(root.xYConstructionPlane)
        for ring in loops:
            if isinstance(ring, dict):
                sketch.sketchCurves.sketchCircles.addByCenterRadius(
                    pt(*ring["center"]), ring["radius"] / 10
                )
            else:
                for p, q in zip(ring, ring[1:] + ring[:1]):
                    sketch.sketchCurves.sketchLines.addByTwoPoints(pt(*p), pt(*q))
        profile = max(
            sketch.profiles,
            key=lambda p: (p.profileLoops.count, p.areaProperties().area),
        )
        ext = root.features.extrudeFeatures
        ops = adsk.fusion.FeatureOperations
        inp = ext.createInput(
            profile,
            ops.NewBodyFeatureOperation if body is None else ops.CutFeatureOperation,
        )
        if body is not None:
            inp.participantBodies = [body]
        inp.setDistanceExtent(False, adsk.core.ValueInput.createByReal(-depth / 10))
        return ext.add(inp).bodies.item(0)

    blank = prism([stock], 7)
    body = prism(rings, 2, blank)
    body.name = name
    inp = cam.setups.createInput(adsk.cam.OperationTypes.MillingOperation)
    inp.models = [body]
    inp.stockMode = adsk.cam.SetupStockModes.RelativeBoxStock
    inp.parameters.itemByName("wcs_origin_mode").expression = "'modelOrigin'"
    inp.parameters.itemByName("job_stockOffsetMode").expression = "'keep'"
    setup = cam.setups.add(inp)
    setup.name = name
    return setup


def operation(setup, tool, width=0.9):
    o = setup.operations.createInput("adaptive2d")
    o.tool = adsk.cam.Tool.createFromJson(tool)
    for key, expr in {
        "tool_spindleSpeed": "12000 rpm",
        "tool_feedCutting": "600 mm/min",
        "tool_feedRamp": "150 mm/min",
        "tool_feedPlunge": "150 mm/min",
        "noEngagementFeedrate": "1200 mm/min",
        "rampAngle": "3 deg",
        "optimalLoad": f"{width} mm",
        "useStockToLeave": "false",
        "tolerance": "0.01 mm",
        "stayDownLevel": "'level10'",
        "liftHeight": "0 mm",
        "direction": "'climb'",
        "bothWays": "false",
        "topHeight_mode": "'from stock top'",
        "bottomHeight_mode": "'from contour'",
    }.items():
        o.parameters.itemByName(key).expression = expr
    face = max(
        (f for f in setup.models[0].faces if abs(f.pointOnFace.z + 0.2) < 1e-6),
        key=lambda f: f.area,
    )
    value = o.parameters.itemByName("pockets").value
    sel = value.getCurveSelections()
    pocket = sel.createNewPocketSelection()
    pocket.inputGeometry = [face]
    value.applyCurveSelections(sel)
    return setup.operations.add(o)


def record(app, cam, setup, tmp):
    import json

    op = setup.operations.item(0)
    name = setup.name
    data = {
        "version": app.version,
        "case": name,
        "operation": op.strategy,
        "valid": op.isToolpathValid,
        "has_path": op.hasToolpath,
        "error": op.error,
        "warning": op.warning,
        "volume_cm3": setup.models[0].volume,
        "wcs": setup.workCoordinateSystem.asArray(),
        "parameters": {},
    }
    for p in op.parameters:
        if not p.isEnabled or p.name.startswith("group_"):
            continue
        try:
            v = p.value.value
            if isinstance(v, (float, int, bool)) or p.value.objectType.endswith(
                "ChoiceParameterValue"
            ):
                data["parameters"][p.name] = v
        except (AttributeError, RuntimeError):
            pass
    if data["valid"] and data["has_path"]:
        time = cam.getMachiningTime(op, 100, 30, 0)
        data["time"] = {
            key: getattr(time, key)
            for key in [
                "feedDistance",
                "rapidDistance",
                "machiningTime",
                "totalFeedTime",
                "totalRapidTime",
            ]
        }
        cfg = adsk.cam.PostProcessInput.create(
            name,
            tmp + "trace.cps",
            tmp,
            adsk.cam.PostOutputUnitOptions.MillimetersOutput,
        )
        cfg.isOpenInEditor = False
        data["exported"] = cam.postProcess(op, cfg)
    with open(tmp + name + ".json", "w") as f:
        json.dump(data, f, indent=2)
    return name, data.get("exported"), data["error"], data["warning"]


def multi(root, cam, name, occ, tool):
    assert occ.bRepBodies.count == 1 and occ.childOccurrences.count == 0
    body = occ.bRepBodies.item(0)
    occ.component.name = name
    inp = cam.setups.createInput(adsk.cam.OperationTypes.MillingOperation)
    inp.models = [body]
    inp.stockMode = adsk.cam.SetupStockModes.RelativeBoxStock
    for key, expr in {
        "wcs_origin_mode": "'modelOrigin'",
        "job_stockOffsetMode": "'simple'",
        "job_stockOffsetSides": "2 mm",
        "job_stockOffsetTop": "1 mm",
        "job_stockOffsetBottom": "1 mm",
    }.items():
        inp.parameters.itemByName(key).expression = expr
    s = cam.setups.add(inp)
    s.name = "multi-" + name
    op = s.operations.createInput("adaptive")
    op.tool = adsk.cam.Tool.createFromJson(tool)
    for key, expr in {
        "tool_spindleSpeed": "12000 rpm",
        "tool_feedCutting": "600 mm/min",
        "tool_feedRamp": "150 mm/min",
        "tool_feedPlunge": "150 mm/min",
        "rampAngle": "3 deg",
        "noEngagementFeedrate": "1200 mm/min",
        "tolerance": "0.02 mm",
        "optimalLoad": "0.9 mm",
        "useStockToLeave": "true",
        "stockToLeave": "0.3 mm",
        "verticalStockToLeave": "0.3 mm",
        "stayDownLevel": "'level10'",
        "liftHeight": "0 mm",
        "direction": "'climb'",
        "bothWays": "false",
        "maximumStepdown": "3 mm",
        "fineStepdown": "0.6 mm",
        "topHeight_mode": "'from stock top'",
        "bottomHeight_mode": "'from stock top'",
        "bottomHeight_offset": "-15 mm",
    }.items():
        op.parameters.itemByName(key).expression = expr
    return s.operations.add(op)
