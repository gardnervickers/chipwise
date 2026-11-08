"""Local dashboard worker: isolated per-operation results and profile discovery."""
import json, math, os, sys
from dataclasses import asdict, replace
from .repository import YamlRepository
from .panel_cli import calculate_operation
from .parallel import default_workers, run_in_order
from .profiles import list_builtin_profiles, load_machine_profile, load_material_profile


def catalog():
    from .cut_profiles import cut_profile_catalog
    result={"materials":[],"machines":[]}
    for kind,loader in (("materials",load_material_profile),("machines",load_machine_profile)):
        for name in list_builtin_profiles(kind):
            try:
                profile=loader(name)
                record={"id":name,"name":profile.name}
                if kind=="machines":
                    record.update(asdict(profile))
                result[kind].append(record)
            except (ValueError,OSError,KeyError):continue
    # Older Python callers can still discover their material/machine profiles.
    # A configured Fusion worker requires the native catalog and propagates a
    # missing/stale-backend error rather than offering a different calculator.
    if os.environ.get("FUSION_CAM_FEEDS_BACKEND") == "rust" or os.environ.get("FUSION_CAM_FEEDS_NATIVE"):
        result["cutting_profiles"]=cut_profile_catalog()
    return result


MACHINE_FIELDS=("min_rpm","max_rpm","peak_torque_rpm","max_feed_mm_min","spindle_power_kw","power_scale","torque_scale","surface_speed_scale","chipload_scale")

def save_machine(record_id, values, expected):
    if record_id not in list_builtin_profiles("machines"):raise ValueError("Unknown machine configuration")
    current=load_machine_profile(record_id)
    # Compare in JSON form: the palette round-trips tuples (speed ranges) as lists.
    if json.loads(json.dumps(asdict(current)))!=json.loads(json.dumps(expected)):raise ValueError("Machine configuration changed; reopen it before saving")
    if set(values)!=set(MACHINE_FIELDS):raise ValueError("Supply all machine configuration fields")
    normalized={key:float(values[key]) for key in MACHINE_FIELDS}
    if any(not math.isfinite(value) or value<=0 for value in normalized.values()):raise ValueError("Machine values must be finite and positive")
    if not normalized["min_rpm"]<=normalized["peak_torque_rpm"]<=normalized["max_rpm"]:raise ValueError("RPM limits must contain the peak torque RPM")
    machine=replace(current,**normalized)
    YamlRepository().save_machine(record_id,machine)
    return {"ok":True,"machine":{**asdict(machine),"id":record_id},"catalog":catalog()}


# A worker process takes about as long to start as a few calculations, so a
# batch only spreads over workers when it holds enough operations to gain.
PARALLEL_BATCH_SIZE=12


def calculate_batch(jobs,workers=None):
    """Each job's result, in order. Jobs are independent, so a large batch runs in worker processes."""
    if workers is None:workers=default_workers() if len(jobs)>=PARALLEL_BATCH_SIZE else 1
    return run_in_order(_calculate_job,[(job,) for job in jobs],workers)


def _calculate_job(job):
    try:
        request=dict(job["request"])
        limits=dict(request.get("machine_limits",{}))
        for key,value in request.pop("machine_overrides",{}).items():
            if key not in {"max_rpm","min_rpm","max_feed_mm_min","spindle_power_kw"}:raise ValueError("Unknown machine limit")
            value=float(value)
            if not math.isfinite(value) or value<=0:raise ValueError("Machine limits must be finite and positive")
            if limits.get(key) and limits[key]>0:
                value=max(value,limits[key]) if key=="min_rpm" else min(value,limits[key])
            limits[key]=value
        request["machine_limits"]=limits
        payload=calculate_operation(request)
    except Exception as error:
        payload={"ok":False,"error":str(error),**getattr(error,"payload",{})}
    return {"id":job["id"],"fingerprint":job["fingerprint"],"revision":job.get("revision"),"payload":payload}


def main():
    try:
        data=json.load(sys.stdin)
        if data.get("action")=="catalog":result={"ok":True,"catalog":catalog()}
        elif data.get("action")=="save_machine":result=save_machine(data["id"],data["values"],data["expected"])
        else:result={"ok":True,"results":calculate_batch(data["jobs"])}
    except Exception as error:result={"ok":False,"error":str(error)}
    print(json.dumps(result,allow_nan=False))
    return 0 if result["ok"] else 1

if __name__=="__main__":raise SystemExit(main())
