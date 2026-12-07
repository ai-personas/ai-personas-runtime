#!/usr/bin/env python3
"""Trusted read-only render adapters. Never imports or executes artifact scripts."""
import argparse, hashlib, json, math, os, sys, tempfile, zipfile
from pathlib import Path

MAX_EXTRACTED_MEMBER_BYTES = 64 * 1024 * 1024
MAX_TOTAL_EXTRACTED_BYTES = 128 * 1024 * 1024
MAX_HDF5_DATASET_ELEMENTS = 1_000_000
MAX_HDF5_DATASET_BYTES = 64 * 1024 * 1024
MAX_HDF5_TOTAL_ELEMENTS = 4_000_000
MAX_HDF5_ATTR_ELEMENTS = 4_096
MAX_HDF5_ATTR_TEXT_BYTES = 65_536
MAX_HDF5_DATASETS = 4_096

def drawing_declarations(src, doc):
    """Read stored units and layer names, not defaults inserted by the CAD reader."""
    from ezdxf.lldxf.tagger import ascii_tags_loader, binary_tags_loader
    from ezdxf.lldxf.tags import group_tags
    from ezdxf.lldxf.validator import is_binary_dxf_file

    def scan(tags):
        units = section = table = None
        names = set()
        for group in group_tags(tags):
            kind = group[0].value
            if kind == "SECTION":
                section = group.get_first_value(2)
                if section == "HEADER":
                    for i, tag in enumerate(group):
                        if tag == (9, "$INSUNITS"):
                            value = group[i + 1]
                            if value.code != 70 or units is not None:
                                raise ValueError("Ambiguous $INSUNITS in drawing header.")
                            units = int(value.value)
            elif kind == "ENDSEC":
                section = table = None
            elif section == "TABLES":
                if kind == "TABLE":
                    table = group.get_first_value(2)
                elif kind == "ENDTAB":
                    table = None
                elif table == "LAYER" and kind == "LAYER":
                    names.add(doc.layers.key(group.get_first_value(2)))
        return units, names

    if is_binary_dxf_file(str(src)):
        return scan(binary_tags_loader(src.read_bytes()))
    with src.open(encoding=doc.output_encoding, errors="surrogateescape") as stream:
        return scan(ascii_tags_loader(stream))


def drawing_register(src, doc):
    from ezdxf.units import InsertUnits
    code, declared = drawing_declarations(src, doc)
    layers = {}

    def layer(name):
        key = doc.layers.key(name)  # DXF layer references are case-insensitive.
        if key not in layers:
            if len(layers) == 2048:
                raise ValueError("Layer register preview limit: 2,048 layers.")
            layers[key] = dict(name=name, state="No layer table entry", kinds={}, circles=[])
        return layers[key]

    for entry in doc.layers:
        if doc.layers.key(entry.dxf.name) not in declared:
            continue
        flags = [s for s, yes in (("Off", entry.is_off()), ("Frozen", entry.is_frozen())) if yes]
        layer(entry.dxf.name)["state"] = " · ".join(flags) or "On"
    count = 0
    for e in doc.modelspace():
        row = layer(e.dxf.layer)
        kind = e.dxftype()
        row["kinds"][kind] = row["kinds"].get(kind, 0) + 1
        if kind != "CIRCLE":
            continue
        count += 1
        if count > 8192:
            raise ValueError("Layer register preview limit: 8,192 direct circles.")
        if not e.dxf.hasattr("center") or not e.dxf.hasattr("radius") or e.dxf.radius <= 0:
            raise ValueError("A modelspace CIRCLE has no usable centre or radius.")
        frame = e.ocs()
        centre = list(frame.to_wcs(e.dxf.center))
        normal = list(frame.uz)
        if not all(math.isfinite(v) for v in [*centre, *normal, 2*e.dxf.radius]):
            raise ValueError("A modelspace CIRCLE has non-finite geometry.")
        row["circles"].append(dict(handle=e.dxf.handle, center=centre, normal=normal, radius=e.dxf.radius))
    try:
        units = InsertUnits(code).name
    except ValueError:
        units = "Not specified" if code is None else "Unrecognized"
    if code is not None:
        units += f" · $INSUNITS {code}"
    return dict(units=units, layers=list(layers.values()))


def dxf(src, dst, *, register=True):
    import ezdxf
    from ezdxf.addons.drawing import Frontend, RenderContext, layout
    from ezdxf.addons.drawing.svg import SVGBackend
    doc=ezdxf.readfile(str(src)); backend=SVGBackend()
    Frontend(RenderContext(doc),backend).draw_layout(doc.modelspace(),finalize=True)
    dst.write_text(backend.get_string(layout.Page(297,210,units=layout.Units.mm),
        settings=layout.Settings(fit_page=True,output_layers=True)),encoding="utf-8")
    if register:
        # A register failure must not discard a usable composite drawing.
        try:
            record = drawing_register(src, doc)
            digest = hashlib.sha256()
            with src.open("rb") as stream:
                for block in iter(lambda: stream.read(1024 * 1024), b""):
                    digest.update(block)
            record["sha256"] = digest.hexdigest()
        except Exception as err:
            record = {"error": str(err)}
        try:
            dst.with_suffix(".layers.json").write_text(json.dumps(record, allow_nan=False), encoding="utf-8")
        except OSError as err:
            print(f"Layer register unavailable: {err}", file=sys.stderr)
    return {"kind":"svg","entities":sum(1 for _ in doc.modelspace()),
        "note":"DXF modelspace only; paper layouts, external references, proxy entities and CAD constraints are not represented."}

def cad(src,dst):
    from OCP.BRep import BRep_Builder
    from OCP.BRepTools import BRepTools
    from OCP.TopoDS import TopoDS_Shape
    from OCP.STEPControl import STEPControl_Reader
    from OCP.IGESControl import IGESControl_Reader
    ext=src.suffix.lower()
    if ext in (".step",".stp",".iges",".igs"):
        reader=STEPControl_Reader() if ext in (".step",".stp") else IGESControl_Reader()
        status=reader.ReadFile(str(src))
        if int(status)!=1: raise ValueError("Open CASCADE rejected the CAD source (status {}).".format(int(status)))
        if reader.TransferRoots()==0: raise ValueError("No transferable geometry roots.")
        shape=reader.OneShape(); kind="STEP" if ext in (".step",".stp") else "IGES"
    elif ext==".fcstd":
        with zipfile.ZipFile(src) as z:
            members=z.infolist()
            infos=sorted((i for i in members if i.filename.lower().endswith((".brp",".brep"))),key=lambda i:i.filename)
            if not infos: raise ValueError("FreeCAD archive has no stored BREP shape members.")
            shapes=[]
            total_extracted=0
            for info in infos:
                if info.file_size > MAX_EXTRACTED_MEMBER_BYTES:
                    raise ValueError("A stored FreeCAD BREP member exceeds the 64 MiB preview extraction limit.")
                # The parent viewer owns this output directory. Keeping extracted
                # members here also lets it clean up after converter cancellation.
                with tempfile.NamedTemporaryFile(suffix=".brep",dir=dst.parent,delete=False) as tmp:
                    tmpname=tmp.name
                    try:
                        member_bytes=0
                        with z.open(info,"r") as member:
                            while True:
                                chunk=member.read(65536)
                                if not chunk: break
                                member_bytes+=len(chunk)
                                total_extracted+=len(chunk)
                                if member_bytes > MAX_EXTRACTED_MEMBER_BYTES or total_extracted > MAX_TOTAL_EXTRACTED_BYTES:
                                    raise ValueError("FreeCAD BREP members exceed the preview extraction size limit.")
                                tmp.write(chunk)
                    except Exception:
                        os.unlink(tmpname)
                        raise
                try:
                    sh=TopoDS_Shape()
                    if not BRepTools.Read_s(sh,tmpname,BRep_Builder()) or sh.IsNull():
                        raise ValueError("A stored FreeCAD BREP member could not be decoded; no partial assembly preview was produced.")
                    shapes.append(sh)
                finally: os.unlink(tmpname)
        if not shapes: raise ValueError("No valid stored BREP geometry found.")
        if len(shapes)==1: shape=shapes[0]
        else:
            from OCP.TopoDS import TopoDS_Compound
            shape=TopoDS_Compound(); builder=BRep_Builder(); builder.MakeCompound(shape)
            for sh in shapes: builder.Add(shape,sh)
        kind="FreeCAD stored BREP"
    else: raise ValueError("Unsupported CAD source extension.")
    if shape.IsNull(): raise ValueError("CAD source produced an empty shape.")
    from OCP.BRepMesh import BRepMesh_IncrementalMesh
    from OCP.StlAPI import StlAPI_Writer
    mesher=BRepMesh_IncrementalMesh(shape,0.15,False,0.35,True); mesher.Perform()
    if not mesher.IsDone(): raise ValueError("Open CASCADE tessellation failed.")
    writer=StlAPI_Writer(); writer.ASCIIMode=False
    if not writer.Write(shape,str(dst)): raise ValueError("Could not write STL preview.")
    return {"kind":"mesh","source_kind":kind,
        "note":"{} decoded with Open CASCADE and tessellated (0.15 model-unit linear deflection). PMI, colors, constraints, parametric history and assembly semantics are not preserved.".format(kind)}

def clean(v):
    if isinstance(v,bytes): return v.decode("utf-8",errors="replace")
    if hasattr(v,"item"):
        try:
            scalar=v.item()
            # Extended NumPy scalar types can return another scalar of the
            # same type. Keep their textual value instead of recursing forever.
            if type(scalar) is not type(v): return clean(scalar)
        except (ValueError,TypeError): pass
    if isinstance(v,(list,tuple)): return [clean(x) for x in v]
    if isinstance(v,float) and not math.isfinite(v): return None
    if v is None or isinstance(v,(str,int,float,bool)): return v
    return str(v)

def hdf5(src,dst):
    import h5py, numpy as np
    datasets={}; links={}
    total_elements=0
    datasets_truncated=False

    def attributes(obj):
        # Attributes remain metadata; arrays should not turn into opaque NumPy
        # display strings. No referenced objects or linked files are opened.
        out={}
        for key,value in obj.attrs.items():
            if isinstance(value,np.ndarray) and value.size > MAX_HDF5_ATTR_ELEMENTS:
                out[str(key)]=(
                    f"<ndarray shape={list(value.shape)} dtype={value.dtype} "
                    f"exceeds {MAX_HDF5_ATTR_ELEMENTS}-element attribute preview limit>"
                )
            elif isinstance(value,(bytes,str)) and len(value) > MAX_HDF5_ATTR_TEXT_BYTES:
                out[str(key)]=clean(value[:MAX_HDF5_ATTR_TEXT_BYTES]) + "... [truncated]"
            else:
                out[str(key)]=clean(value.tolist() if isinstance(value,np.ndarray) else value)
        return out

    def preview(obj):
        nonlocal total_elements
        shape=None if obj.shape is None else list(obj.shape)
        entry={"dtype":str(obj.dtype),"shape":shape,
               "dataspace":"null" if shape is None else "scalar" if not shape else "simple"}
        try:
            entry["attributes"]=attributes(obj)
        except (OSError,ValueError,TypeError):
            entry["attributes_error"]="Attributes could not be decoded; dataset values are considered separately."
        if shape is None:
            # HDF5 null dataspaces have no values; they are not scalar datasets
            # and must not prevent inspection of other datasets in this file.
            entry.update(preview_status="empty_dataspace",data=None)
            return entry
        if obj.is_virtual or obj.external:
            # Missing VDS sources may legitimately read as fill values. Do not
            # present those as observed source data in a selected-file preview.
            entry.update(preview_status="linked_data_unavailable",
                         preview_error="Virtual mappings or external storage require source resolution; this preview does not resolve those sources.")
            return entry
        if obj.dtype.kind in ("O","V"):
            entry.update(preview_status="unsupported_dtype",
                         preview_error="Variable-length, reference, compound or opaque values are not converted.")
            return entry
        num_elements=math.prod(shape) if shape else 1
        raw_bytes=num_elements * int(obj.dtype.itemsize)
        if num_elements > MAX_HDF5_DATASET_ELEMENTS or raw_bytes > MAX_HDF5_DATASET_BYTES:
            entry.update(
                preview_status="size_limit_exceeded",
                preview_error=(
                    f"Dataset has {num_elements} elements ({raw_bytes} bytes), exceeding the "
                    f"preview limit ({MAX_HDF5_DATASET_ELEMENTS} elements / "
                    f"{MAX_HDF5_DATASET_BYTES // (1024 * 1024)} MiB)."
                ),
            )
            return entry
        if total_elements + num_elements > MAX_HDF5_TOTAL_ELEMENTS:
            entry.update(
                preview_status="size_limit_exceeded",
                preview_error=(
                    f"Combined HDF5 preview exceeds the {MAX_HDF5_TOTAL_ELEMENTS}-element total preview limit."
                ),
            )
            return entry
        arr=np.asarray(obj[()])
        total_elements += num_elements
        # Preserve rank and row/column relationships for the native JSON table
        # viewer. In particular, a matrix must not become one flattened column.
        if obj.dtype.kind == "f" and obj.dtype.itemsize > 8:
            entry["value_representation"]="Extended-precision values are text; numeric plots can lose precision."
        entry.update(preview_status="complete_values",
                     preview_shape=list(arr.shape),
                     preview_selection={"start":[0]*len(shape),"stop":shape,"step":[1]*len(shape)},
                     data=clean(arr.tolist()))
        return entry

    with h5py.File(src,"r") as h:
        # An iterative walk has no application depth limit. Object identity
        # prevents actual hard-link cycles without hiding the alias path.
        visited={}; pending=[(h, "")]
        while pending:
            group,prefix=pending.pop()
            address=h5py.h5o.get_info(group.id).addr
            if address in visited:
                links[prefix]={"kind":"hard_group_alias","target":visited[address] or "/"}
                continue
            visited[address]=prefix
            for key in sorted(group.keys()):
                name=(prefix+"/"+key).lstrip("/")
                link=group.get(key,getlink=True)
                if not isinstance(link,h5py.HardLink):
                    links[name]={"kind":type(link).__name__,"target":getattr(link,"path",None),
                                 "file":getattr(link,"filename",None),"status":"source_not_resolved"}
                    continue
                obj=group.get(key)
                if isinstance(obj,h5py.Group): pending.append((obj,name)); continue
                if not isinstance(obj,h5py.Dataset): continue
                if len(datasets) >= MAX_HDF5_DATASETS:
                    datasets_truncated=True
                    break
                try:
                    entry=preview(obj)
                except (OSError,ValueError,TypeError):
                    # An unsupported/unreadable dataset must not erase valid
                    # siblings. It gets no fabricated values or success label.
                    entry={"preview_status":"read_error",
                           "preview_error":"Dataset metadata or values could not be decoded."}
                datasets[name]=entry
            if datasets_truncated:
                break
        try:
            attrs=attributes(h); attrs_error=None
        except (OSError,ValueError,TypeError):
            attrs={}; attrs_error="File attributes could not be decoded."
    payload={"format":"HDF5","file_attributes":attrs,"datasets":datasets,"links":links,
             "coverage":{"dataset_count":len(datasets),"unique_groups":len(visited),
                         "datasets_truncated":datasets_truncated}}
    if attrs_error is not None: payload["file_attributes_error"]=attrs_error
    dst.write_text(json.dumps(payload,ensure_ascii=False,allow_nan=False),encoding="utf-8")
    return {"kind":"json","dataset_count":len(datasets),
        "note":"Readable supported datasets are previewed up to safety limits (1M elements / 64 MiB per dataset, 4M elements total). Oversized datasets, null dataspaces, unavailable linked data and per-dataset errors are explicit. External/soft links and virtual/external-storage sources are not resolved; link targets and hard-group aliases are listed. Nonfinite JSON floats become null, and extended scalar types may be text. Dimension scales and references are not resolved."}

def font_specimen(src, dst):
    from PIL import Image, ImageDraw, ImageFont
    path = src
    if src.suffix.lower() in (".woff", ".woff2"):
        from fontTools.ttLib import TTFont
        path = dst.with_suffix(".otf")
        with TTFont(src) as font:
            font.flavor = None
            font.save(path)
    image = Image.new("RGB", (1200, 710), "#f4efe4")
    draw = ImageDraw.Draw(image)
    face = ImageFont.truetype(str(path), 44)
    family, style = face.getname()
    draw.line((54, 110, 1146, 110), fill="#bbb3a2", width=2)
    draw.line((54, 416, 1146, 416), fill="#bbb3a2", width=2)
    def line(text, size, top, ink="#272620"):
        font = ImageFont.truetype(str(path), size)
        width = draw.textlength(text, font=font)
        if width > 1092:
            font = ImageFont.truetype(str(path), max(8, int(size * 1092 / width)))
        draw.text((54, top), text, font=font, fill=ink, anchor="lt")
    line(f"{family}  /  {style}", 44, 45)
    line("Aa Bb Cc", 224, 154)
    line("ABCDEFGHIJKLMNOPQRSTUVWXYZ", 52, 455)
    line("abcdefghijklmnopqrstuvwxyz", 54, 540)
    line("0123456789   &!?  @#%  ()", 48, 633, "#6b5141")
    image.save(dst)
    return {"family": family, "style": style, "face_index": 0}


def gerber(src, dst):
    try:
        from gerbonara import ExcellonFile, GerberFile
        from gerbonara.utils import MM
    except ImportError as exc:
        raise ValueError(f"Install Gerbonara for Studio's python3 to plot CAM layers ({exc}).") from exc
    ext = src.suffix.lower().lstrip(".")
    is_drill = ext in ("drl", "xln", "exc")
    cls = ExcellonFile if is_drill else GerberFile
    try:
        text = src.read_text(encoding="utf-8-sig")
    except UnicodeDecodeError:
        text = src.read_text(encoding="latin-1")
    plot = cls.from_string(text)
    if plot.import_settings is None or plot.import_settings.unit is None or any(obj.unit is None for obj in plot.objects):
        raise ValueError("The file does not specify units for its geometry.")
    box = plot.bounding_box(MM)
    if box is None:
        raise ValueError("No plotted geometry in this CAM file.")
    (x0, y0), (x1, y1) = box
    w, h = x1 - x0, y1 - y0
    if not (all(map(math.isfinite, (x0, y0, x1, y1))) and w > 0 and h > 0):
        raise ValueError("Invalid CAM artwork bounds.")
    pad = max(w, h) * 0.04
    vw, vh = w + 2 * pad, h + 2 * pad
    fg = "#1d6f5c" if not is_drill else "#b24a2f"
    bg = "#ffffff"
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{vw:.4f}mm" height="{vh:.4f}mm" viewBox="0 0 {vw:.4f} {vh:.4f}">',
        f'<rect width="{vw:.4f}" height="{vh:.4f}" fill="{bg}"/>',
        f'<g transform="matrix(1 0 0 -1 {pad - x0:.4f} {y1 + pad:.4f})">',
    ]
    for obj in plot.svg_objects(svg_unit=MM, fg=fg, bg=bg):
        parts.append(str(obj))
    parts.append("</g></svg>")
    dst.write_text("\n".join(parts), encoding="utf-8")
    return {"kind": "svg", "format": "Excellon" if is_drill else "Gerber", "objects": len(plot.objects)}


def main():
    p=argparse.ArgumentParser(); p.add_argument("mode",choices=("dxf","converted-dxf","cad","hdf5","font","gerber")); p.add_argument("source",type=Path); p.add_argument("target",type=Path); a=p.parse_args()
    if not a.source.is_file(): p.error("source is not a regular file")
    a.target.parent.mkdir(parents=True,exist_ok=True)
    try:
        result={"dxf":dxf,"converted-dxf":lambda s,d: dxf(s,d,register=False),"cad":cad,"hdf5":hdf5,"font":font_specimen,"gerber":gerber}[a.mode](a.source,a.target)
        print(json.dumps(result,ensure_ascii=False)); return 0
    except Exception as e:
        print("{}: {}".format(type(e).__name__,e),file=sys.stderr); return 2
if __name__=="__main__": raise SystemExit(main())
