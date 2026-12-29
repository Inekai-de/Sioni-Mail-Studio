# Mailbox copies for Sioni Mail Studio. Loaded by outlook.ps1 in the same STA.
$SioniProps='http://schemas.microsoft.com/mapi/string/{00020329-0000-0000-C000-000000000046}/'
$MapiTags='http://schemas.microsoft.com/mapi/proptag/'

function Release-MailObject($value) {
    if ($null -ne $value -and [Runtime.InteropServices.Marshal]::IsComObject($value)) {
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($value)
    }
}
function Optional-MailProperty($obj,[string]$key) {
    try {return $obj.PropertyAccessor.GetProperty($key)} catch {return $null}
}
function Original-MailPart($item) {
    $parts=$item.Attachments
    try {
        # Sioni adds the original last. Check its marker rather than trusting its name.
        for ($i=$parts.Count;$i -ge 1;$i--) {
            $part=$parts.Item($i)
            if ((Optional-MailProperty $part ($SioniProps+'SioniOriginalPartV1')) -eq '1') {return $part}
            Release-MailObject $part
        }
    } finally {Release-MailObject $parts}
    throw 'Das gespeicherte Nachrichtenoriginal fehlt.'
}
function Hash-OriginalPart($part,$scratch) {
    $sha=[Security.Cryptography.SHA256]::Create()
    try {
        # PropertyAccessor can read small binaries without any filesystem round trip.
        if ($part.Size -le 262144) {
            try {
                [byte[]]$buffer=$part.PropertyAccessor.GetProperty($MapiTags+'0x37010102')
                return @{bytes=[long]$buffer.Length;sha=[BitConverter]::ToString($sha.ComputeHash($buffer)).Replace('-','').ToLowerInvariant()}
            } catch {}
        }
        $part.SaveAsFile($scratch)
        $stream=[IO.File]::OpenRead($scratch)
        try {return @{bytes=$stream.Length;sha=[BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','').ToLowerInvariant()}}
        finally {$stream.Dispose()}
    } finally {$sha.Dispose(); if ([IO.File]::Exists($scratch)) {[IO.File]::Delete($scratch)}}
}
function Read-SioniOriginal($item,$out,$name,$expected) {
    if ($expected -notmatch '^[0-9a-fA-F]{64}$') {throw 'Ungültige Prüfsumme des Nachrichtenoriginals.'}
    $eml=Join-Path $out ($name+'.eml')
    $part=Original-MailPart $item
    try {
        $part.SaveAsFile($eml)
        $sha=[Security.Cryptography.SHA256]::Create()
        try {
            $stream=[IO.File]::OpenRead($eml)
            try {
                if ($stream.Length -gt 67108864 -or $stream.Length -le 0) {throw 'Ungültige Größe des Nachrichtenoriginals.'}
                $actual=[BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','')
            } finally {$stream.Dispose()}
        } finally {$sha.Dispose()}
        if ($actual -ne $expected) {throw 'Das gespeicherte Nachrichtenoriginal hat eine andere Prüfsumme.'}
        $meta=@{key=[string]$item.EntryID;unread=[bool]$item.UnRead;starred=([int]$item.FlagStatus -eq 2);sioniRawOriginal=$true;category=[string]$item.Categories}
        $favorite=Optional-MailProperty $item ($SioniProps+'SioniMailFavoriteV1')
        if ($favorite -and $favorite.Length -le 1000) {$meta.sioniFavorite=($favorite | ConvertFrom-Json)}
        try {if ($item.ReceivedTime.Year -lt 4500) {$meta.date=$item.ReceivedTime.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')}} catch {}
        [IO.File]::WriteAllText((Join-Path $out ($name+'.json')),($meta | ConvertTo-Json -Compress -Depth 4),$utf)
    } catch {
        if ([IO.File]::Exists($eml)) {[IO.File]::Delete($eml)}
        throw
    } finally {Release-MailObject $part}
}
function Mailbox-Folders($root,$plans,[bool]$create) {
    $byId=@{}
    $cache=@{}
    try {
        foreach ($f in $plans) {
            Check-Cancel
            $parent=$root
            foreach ($name in $f.path) {
                $key=([string]$parent.EntryID)+':'+([string]$name)
                if (!$cache.ContainsKey($key)) {
                    try {$cache[$key]=$parent.Folders.Item([string]$name)}
                    catch {if (!$create) {throw}; $cache[$key]=$parent.Folders.Add([string]$name,6)}
                }
                $parent=$cache[$key]
            }
            $byId[[string]$f.id]=$parent
        }
        return @{byId=$byId;cache=$cache}
    } catch {foreach ($f in $cache.Values) {Release-MailObject $f};throw}
}
function New-MailboxEntry($folder,$m) {
    $obj=$folder.Items.Add(0)
    try {
        $obj.Subject=([string]$m.subject) -replace '[\x00-\x1f\x7f\u2028\u2029]',' '
        if ($m.to) {$obj.To=[string]$m.to}
        if ($m.cc) {$obj.CC=[string]$m.cc}
        if ($m.bcc) {$obj.BCC=[string]$m.bcc}
        if ($m.html) {$obj.HTMLBody=[string]$m.body} else {$obj.Body=[string]$m.body}
        $obj.Categories=[string]$m.category
        $obj.UnRead=[bool]$m.unread
        $pa=$obj.PropertyAccessor
        try {
            # A newly constructed item is a draft by default. Set MSGFLAG_UNSENT before the first Save.
            $flags=if ($m.unread) {0} else {1}
            if ($m.draft) {$flags=$flags -bor 8}
            $pa.SetProperty($MapiTags+'0x0E070003',[int]$flags)
            if ($m.sender) {$pa.SetProperty($MapiTags+'0x0C1E001F','SMTP')}
            $pa.SetProperty($SioniProps+'SioniCopyMessageV1',[string]$m.id)
            $pa.SetProperty($SioniProps+'SioniOriginalSHA256',[string]$m.sha)
            if ($null -ne $m.favorite) {
                $pa.SetProperty($SioniProps+'SioniMailFavoriteV1',($m.favorite | ConvertTo-Json -Depth 4 -Compress))
            }
            foreach ($kv in @(@('0x1035001F',$m.mid),@('0x0C1A001F',$m.senderName),@('0x0C1F001F',$m.sender))) {
                if ($kv[1]) {$pa.SetProperty($MapiTags+$kv[0],[string]$kv[1])}
            }
            if ($m.date) {
                $date=[DateTimeOffset]::Parse([string]$m.date,[Globalization.CultureInfo]::InvariantCulture)
                $pa.SetProperty($MapiTags+'0x0E060040',$date.UtcDateTime)
            }
        } finally {Release-MailObject $pa}
        $parts=$obj.Attachments
        try {
            foreach ($a in $m.attachments) {
                $part=$parts.Add([string]$a.path,1,1,[string]$a.filename)
                try {
                    $part.PropertyAccessor.SetProperty($MapiTags+'0x3707001F',[string]$a.filename)
                    if ($a.content_type) {$part.PropertyAccessor.SetProperty($MapiTags+'0x370E001F',[string]$a.content_type)}
                    if ($a.content_id) {$part.PropertyAccessor.SetProperty($MapiTags+'0x3712001F',([string]$a.content_id).Trim('<','>'))}
                    if (!$a.is_attachment -and $a.content_id) {$part.PropertyAccessor.SetProperty($MapiTags+'0x7FFE000B',$true)}
                } finally {Release-MailObject $part}
            }
            $part=$parts.Add([string]$m.raw,1,1,'Original.eml')
            try {
                $part.PropertyAccessor.SetProperty($SioniProps+'SioniOriginalPartV1','1')
                $part.PropertyAccessor.SetProperty($MapiTags+'0x7FFE000B',$true)
            } finally {Release-MailObject $part}
        } finally {Release-MailObject $parts}
        $obj.Save()
        return [string]$obj.EntryID
    } finally {Release-MailObject $obj}
}
function Write-MailboxCopy($map,$plan) {
    $links=[IO.StreamWriter]::new((Join-Path $Exchange 'links.jsonl'),$false,$utf)
    $seq=0
    $used=0L
    try {
        Report-Import 'pst-write' '' $true
        while ($script:processed -lt $plan.total) {
            Check-Cancel
            $page=Join-Path $Exchange ('page-{0:D8}.jsonl' -f $seq)
            if (![IO.File]::Exists($page)) {Start-Sleep -Milliseconds 75;continue}
            foreach ($line in [IO.File]::ReadLines($page,$utf)) {
                Check-Cancel
                $m=$line | ConvertFrom-Json
                $folder=$map.byId[[string]$m.folder]
                if ($null -eq $folder) {throw 'Zielordner fehlt.'}
                try {$entry=New-MailboxEntry $folder $m}
                catch {throw ($folder.Name+' · '+$m.subject+' · '+$_.Exception.Message)}
                $links.WriteLine($entry)
                $script:processed++
                $used+=[long]$m.bytes
                $script:pstBytes=$used
                Report-Import 'pst-write' $folder.Name
            }
            [IO.File]::Delete($page)
            $seq++
        }
        if ($script:processed -ne $plan.total) {throw 'Die Anzahl geschriebener Nachrichten stimmt nicht.'}
        Report-Import 'pst-write' '' $true
    } finally {$links.Dispose()}
}
function Verify-MailboxCopy($map,$plan,$storeId) {
    $counts=@{}
    foreach ($key in $map.byId.Keys) {$counts[$key]=0L}
    $links=[IO.StreamReader]::new((Join-Path $Exchange 'links.jsonl'),$utf)
    $scratch=Join-Path $Exchange 'verify-one.tmp'
    try {
        Report-Import 'pst-verify' '' $true
        foreach ($line in [IO.File]::ReadLines((Join-Path $Exchange 'expected.jsonl'),$utf)) {
            Check-Cancel
            $v=$line | ConvertFrom-Json
            $id=$links.ReadLine()
            if ([string]::IsNullOrWhiteSpace($id)) {throw 'Eine gespeicherte Nachricht fehlt.'}
            $obj=$ns.GetItemFromID($id,$storeId)
            $folder=$map.byId[[string]$v.folder]
            try {
                $isDraft=(([int]$obj.PropertyAccessor.GetProperty($MapiTags+'0x0E070003') -band 8) -ne 0)
                $partCount=if ($null -eq $v.parts) {0} else {@($v.parts).Count}
                if ($obj.Parent.EntryID -ne $folder.EntryID -or [string]$obj.Subject -cne (([string]$v.subject) -replace '[\x00-\x1f\x7f\u2028\u2029]',' ') -or
                    [bool]$obj.UnRead -ne [bool]$v.unread -or [string]$obj.Categories -cne [string]$v.category -or
                    $obj.Attachments.Count -ne (1+$partCount) -or
                    $isDraft -ne [bool]$v.draft -or
                    (Optional-MailProperty $obj ($SioniProps+'SioniCopyMessageV1')) -cne [string]$v.id -or
                    (Optional-MailProperty $obj ($SioniProps+'SioniOriginalSHA256')) -ne [string]$v.sha) {
                    throw 'Nachricht, Ordner, Lesestatus oder Anhänge stimmen nicht überein.'
                }
                $favorite=Optional-MailProperty $obj ($SioniProps+'SioniMailFavoriteV1')
                if ($null -ne $v.favorite) {
                    $fc=$favorite | ConvertFrom-Json
                    if ($null -eq $fc -or [bool]$fc.sender -ne [bool]$v.favorite.sender -or
                        [string]$fc.label.name -cne [string]$v.favorite.label.name -or
                        [string]$fc.label.color -ne [string]$v.favorite.label.color) {throw 'Favoritenmarkierung stimmt nicht überein.'}
                } elseif ($favorite) {throw 'Unerwartete Favoritenmarkierung.'}
                $partIndex=0
                foreach ($at in $v.parts) {
                    $partIndex++
                    $actualPart=$obj.Attachments.Item($partIndex)
                    try {
                        $data=Hash-OriginalPart $actualPart $scratch
                        $cid=Optional-MailProperty $actualPart ($MapiTags+'0x3712001F')
                        if ($data.sha -ne [string]$at.sha -or $data.bytes -ne [long]$at.size -or
                            [string]$actualPart.FileName -cne [string]$at.filename -or ([string]$cid).Trim('<','>') -cne ([string]$at.cid).Trim('<','>')) {
                            throw ('Der gespeicherte Anhang stimmt nicht überein: '+$at.filename)
                        }
                    } finally {Release-MailObject $actualPart}
                }
                $part=Original-MailPart $obj
                try {$raw=Hash-OriginalPart $part $scratch} finally {Release-MailObject $part}
                if ($raw.sha -ne [string]$v.sha -or $raw.bytes -ne [long]$v.bytes) {throw 'Prüfsumme des gespeicherten Originals stimmt nicht.'}
                $script:pstBytes+=$raw.bytes
                $script:processed++
                $counts[[string]$v.folder]++
                Report-Import 'pst-verify' $folder.Name
            } catch {throw ($folder.Name+' · '+$v.subject+' · '+$_.Exception.Message)}
            finally {Release-MailObject $obj}
        }
        if ($null -ne $links.ReadLine() -or $script:processed -ne $plan.total) {throw 'Anzahl der Nachrichten stimmt nicht überein.'}
        foreach ($key in $counts.Keys) {
            if ($map.byId[$key].Items.Count -ne $counts[$key]) {throw ('Abweichende Anzahl in '+$map.byId[$key].Name)}
        }
        $result=@{messages=$script:processed;folders=$map.byId.Count;bytes=$script:pstBytes}
        [IO.File]::WriteAllText((Join-Path $Exchange 'verified.json'),($result | ConvertTo-Json -Compress),$utf)
        Report-Import 'pst-verify' '' $true
    } finally {$links.Dispose()}
}
function Invoke-MailboxCopy($root,$storeId) {
    $plan=[IO.File]::ReadAllText((Join-Path $Exchange 'pst-plan.json'),$utf) | ConvertFrom-Json
    $script:pstParent=[Diagnostics.Process]::GetProcessById([int]$plan.parentPid)
    [void]$script:pstParent.Handle
    $script:expected=[long]$plan.total
    $script:pstTotalBytes=[long]$plan.bytes
    $script:pstBytes=0L
    $write=$Mode -eq 'WriteMailbox'
    $map=Mailbox-Folders $root $plan.folders $write
    try {
        if ($write) {Write-MailboxCopy $map $plan} else {Verify-MailboxCopy $map $plan $storeId}
    } finally {foreach ($f in $map.cache.Values) {Release-MailObject $f}}
}
