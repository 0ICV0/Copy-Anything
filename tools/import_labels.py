"""Import only the source labels used by the native UI. Never execute upstream code."""
import json,re
from pathlib import Path
from sys import argv
src=Path(argv[1] if len(argv)>1 else "upstream/Edge-Drop-main")/"src/i18n/translations.ts"
s=src.read_text(encoding="utf-8")
read=json.JSONDecoder().raw_decode
langs={m[1]:read(s[m.end():])[0] for m in re.finditer(r"export const (\w+): TranslationKeys = ",s)}
meta=read(s.split("export const LANGUAGES: LanguageMeta[] = ",1)[1])[0]
codes=sorted(t["code"] for t in meta if t["code"]!="system")
names={t["code"]:t["nativeName"] for t in meta}
assert len(langs)==len(codes)==31 and codes[0]=="ar"
def get(code,key):
    value=langs[code.replace("-","")]
    for k in key.split("."):
        if k not in value and "other" in value:k="other"
        value=value[k]
    assert isinstance(value,str) and value
    brand="Copy Anything"
    return value.replace("Edge-Drop",brand).replace("Edge Drop",brand)
def js(t):
    return json.dumps(t,ensure_ascii=False,separators=(',',':'))
keys=Path("tools/keys.txt").read_text().splitlines()
core="filters.all filters.text filters.links filters.images filters.files header.searchPlaceholder header.settings header.close item.copy item.pinned item.pin item.unpin item.delete item.clear".split()
header="// Generated from Deepender25/Edge-Drop translations (Apache-2.0), with Copy Anything branding.\n"
out=header+'pub const NAMES: [&str;31] = '+js([names[c] for c in codes])+';\npub fn tr(l:usize,key:&str)->&\'static str {\n    match key {\n'
for key in keys:
    out+='        '+js(key)+' => &'+js([get(c,key) for c in codes])+'[l],\n'
out+='        _ => "",\n    }\n}\n'
core_src=header+'pub const LANG:&[(&str,[&str;14])]=&[\n'+''.join('('+js(c)+','+js([get(c,k) for k in core])+'),\n' for c in codes)+'];\n'
for file,data in [('src/lang.rs',core_src),('src/labels.rs',out)]:
    Path(file).write_text(data,encoding='utf8')
print(len(codes),"locales,",len(core)+len(keys),"labels per locale")
