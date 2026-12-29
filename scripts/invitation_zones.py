"""Generate offline transition tables from the local public-domain IANA TZif database.
Source: IANA Time Zone Database 2026c, public-domain zic input from tzdata.
Rebuild the bundled snapshot with Python 3.9+ and zic from the project root:
    mkdir -p /tmp/sioni-zones
    zic -d /tmp/sioni-zones scripts/tzdata-2026c.zi
    cp scripts/tzdata-2026c.zi /tmp/sioni-zones/tzdata.zi
    PYTHONTZPATH=/tmp/sioni-zones python3 scripts/invitation_zones.py --pinned
To update at release time, use an updated system /usr/share/zoneinfo instead
and include its matching tzdata.zi. No timezone lookup requires a network.
"""
from pathlib import Path
import json, sys
from zoneinfo import ZoneInfo, available_timezones, TZPATH
from datetime import datetime, timezone

def epoch(y): return int(datetime(y,1,1,tzinfo=timezone.utc).timestamp())
def transitions(zone):
    def offset(t):return int(datetime.fromtimestamp(t,zone).utcoffset().total_seconds())
    start,stop=epoch(2024),epoch(2102)
    last=offset(start)
    out=[(start,last)]
    # For post-2024 rules changes are more than a day apart.
    for t in range(start+86400,stop,86400):
        nxt=offset(t)
        if nxt==last:continue
        lo,hi=t-86400,t
        while hi-lo>1:
            mid=(hi+lo)//2
            if offset(mid)==last:lo=mid
            else:hi=mid
        out.append((hi,nxt))
        last=nxt
    return tuple(out)

root=next(Path(p) for p in TZPATH if (Path(p)/'tzdata.zi').is_file())
data=dict(source=(root/'tzdata.zi').read_text().splitlines()[0],start=epoch(2025),end=epoch(2101),names={},sets=[])
cache={}
# Some operating systems omit deprecated aliases. The release manifest makes
# the precise selection reproducible on systems where zic also adds these names.
manifest=Path(__file__).with_name('invitation_names.txt')
names=manifest.read_text().splitlines() if '--pinned' in sys.argv else sorted(available_timezones())
for name in names:
    path=root/name
    if not path.is_file() or name in ('localtime','posixrules'):continue
    key=path.read_bytes()
    if key not in cache:
        rules=transitions(ZoneInfo(name))
        if rules not in data['sets']:data['sets'].append(rules)
        cache[key]=data['sets'].index(rules)
    data['names'][name]=cache[key]
if '--pinned' not in sys.argv:manifest.write_text('\n'.join(data['names'])+'\n')
for alias,name in {'W. Europe Standard Time':'Europe/Berlin','Romance Standard Time':'Europe/Paris',
    'GMT Standard Time':'Europe/London','Central Europe Standard Time':'Europe/Budapest',
    'Central European Standard Time':'Europe/Warsaw','Eastern Standard Time':'America/New_York',
    'Central Standard Time':'America/Chicago','Mountain Standard Time':'America/Denver',
    'Pacific Standard Time':'America/Los_Angeles','India Standard Time':'Asia/Kolkata',
    'Tokyo Standard Time':'Asia/Tokyo','China Standard Time':'Asia/Shanghai'}.items():
    data['names'][alias]=data['names'][name]
(Path(__file__).resolve().parents[1]/'src/invite_zones.json').write_text(json.dumps(data,separators=(',',':'))+'\n')
