param([ValidateSet('Import','ImportMsg','Export','WriteMailbox','VerifyMailbox','Stores','ImportStore','ContactFolders','ImportContacts')][string]$Mode,[string]$Pst,[string]$Exchange)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$utf=[Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'outlook-mailboxes.ps1')
function Addr($entry,$fallback) {
    if ($entry -and $entry.Type -eq 'EX') {
        try { $user=$entry.GetExchangeUser(); if ($user.PrimarySmtpAddress) { return $user.PrimarySmtpAddress } } catch {}
    }
    if ($entry -and $entry.Address -like '*@*') { return $entry.Address }
    return $fallback
}
function Check-Cancel {
    if ($script:pstParent -and $script:pstParent.HasExited) {throw 'Sioni wurde beendet.'}
    if ([IO.File]::Exists((Join-Path $Exchange '.sioni-cancel'))) {throw 'Abgebrochen.'}
}
$script:sourceBlocked=0
$script:sourceErrors=0
function Note-Issue($out,$message) {
    if ($message -is [hashtable] -and $message.kind -eq 'blocked') {$script:sourceBlocked++} else {$script:sourceErrors++}
    [IO.File]::AppendAllText((Join-Path $out '.sioni-issues.jsonl'),((ConvertTo-Json -InputObject $message -Compress)+[Environment]::NewLine),$utf)
}
$folderRoles=@{}
function Read-FolderRoles($store) {
    $folderRoles.Clear()
    foreach($pair in @(@(6,'inbox'),@(4,'outbox'),@(5,'sent'),@(16,'drafts'),@(3,'trash'),@(23,'junk'))){
        try {$id=[string]$store.GetDefaultFolder([int]$pair[0]).EntryID;if($id){$folderRoles[$id]=$pair[1]}} catch {}
    }
}
function Write-OutlookItem($item,$out) {
    $name=[Guid]::NewGuid().ToString('N')
    $ext=$null
    switch ([int]$item.Class) {
        43 {
            $ext="eml"
            $sourceUnread=$null
            try {
                $value=$item.UnRead
                if ($value -is [bool]) { $sourceUnread=$value }
            } catch {}
            if ($null -eq $sourceUnread) {
                try {
                    $flags=$item.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/proptag/0x0E070003')
                    if ($null -ne $flags) { $sourceUnread=(([int]$flags -band 1) -eq 0) }
                } catch {}
            }
            $preserved=Optional-MailProperty $item ($SioniProps+'SioniOriginalSHA256')
            if ($preserved) {
                Read-SioniOriginal $item $out $name $preserved
                break
            }
            $mail=[Net.Mail.MailMessage]::new()
            try {
                $from=Addr $item.Sender $item.SenderEmailAddress
                if ($from -notlike '*@*') { $from='unbekannt@localhost.invalid' }
                $mail.From=[Net.Mail.MailAddress]::new($from,[string]$item.SenderName)
                foreach ($r in $item.Recipients) {
                    $address=Addr $r.AddressEntry $r.Address
                    if ($address -notlike '*@*') { continue }
                    $to=[Net.Mail.MailAddress]::new($address,[string]$r.Name)
                    switch ([int]$r.Type) {1 {$mail.To.Add($to)} 2 {$mail.CC.Add($to)} 3 {$mail.Bcc.Add($to)}}
                }
                if ($mail.To.Count+$mail.CC.Count+$mail.Bcc.Count -eq 0) { $mail.To.Add('unbekannt@localhost.invalid') }
                # Preserve the Outlook subject separately. The MIME writer in Rust folds it safely.
                $sourceSubject=$utf.GetString($utf.GetBytes([string]$item.Subject))
                $mail.SubjectEncoding=$utf
                $mail.BodyEncoding=$utf
                $mail.Body=[string]$item.Body
                $html=[string]$item.HTMLBody
                if ($html) { $mail.AlternateViews.Add([Net.Mail.AlternateView]::CreateAlternateViewFromString($html,$utf,'text/html')) }
                $received=$null
                try {$received=$item.ReceivedTime;$mail.Headers.Add('Date',$received.ToUniversalTime().ToString('r'))} catch {}
                try {$mail.Headers.Add('Message-ID',$item.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/proptag/0x1035001F'))} catch {}
                $temp=Join-Path ([IO.Path]::GetTempPath()) ('sioni-pst-'+$name)
                $attachments=$item.Attachments
                $attachmentCount=$attachments.Count
                if ($attachmentCount -or !$script:sharedPickup) {[IO.Directory]::CreateDirectory($temp)|Out-Null}
                try {
                    for ($i=1; $i -le $attachmentCount; $i++) {
                        $a=$attachments.Item($i); $path=Join-Path $temp $i
                        $a.SaveAsFile($path); $part=[Net.Mail.Attachment]::new($path); $part.Name=[IO.Path]::GetFileName($a.FileName)
                        try {$mt=$a.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/proptag/0x370E001F');if($mt){$part.ContentType.MediaType=$mt}} catch {}
                        try {$cid=$a.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/proptag/0x3712001F');if($cid){$part.ContentId=$cid.Trim('<','>');$part.ContentDisposition.Inline=$true}} catch {}
                        $mail.Attachments.Add($part)
                    }
                    $pickup=$script:sharedPickup
                    if (!$pickup) {$pickup=[Net.Mail.SmtpClient]::new()}
                    try {
                        if ($script:sharedPickup) {$pickupDir=$script:sharedDir}
                        else {
                            $pickup.DeliveryMethod=[Net.Mail.SmtpDeliveryMethod]::SpecifiedPickupDirectory
                            $pickupDir=Join-Path $temp 'pickup'
                            [IO.Directory]::CreateDirectory($pickupDir)|Out-Null
                            $pickup.PickupDirectoryLocation=$pickupDir
                        }
                        $pickup.Send($mail)
                        $pick=[IO.Directory]::GetFiles($pickupDir,'*.eml')[0]
                        $key=[string]$item.EntryID
                        try {
                            $binary=$item.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/proptag/0x65E00102')
                            if ($binary.Length) {$key=[Convert]::ToBase64String($binary)}
                        } catch {}
                        $meta=@{key=$key;outlookSubject=$sourceSubject;starred=([int]$item.FlagStatus -eq 2)}
                        try {
                            $savedFavorite=$item.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/string/{00020329-0000-0000-C000-000000000046}/SioniMailFavoriteV1')
                            if ($savedFavorite -and $savedFavorite.Length -le 1000) {
                                $meta.sioniFavorite=($savedFavorite | ConvertFrom-Json -ErrorAction Stop)
                            }
                        } catch {}
                        if ($null -ne $sourceUnread) { $meta.unread=$sourceUnread }
                        try {if($received -and $received.Year -lt 4500){$meta.date=$received.ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")}} catch {}
                        [IO.File]::WriteAllText((Join-Path $out ($name+'.json')),($meta | ConvertTo-Json -Compress -Depth 4),$utf)
                        [IO.File]::Move($pick,(Join-Path $out ($name+'.eml')))
                    } catch {
                        if ($script:sharedPickup) {
                            foreach ($left in [IO.Directory]::GetFiles($pickupDir,'*.eml')) {[IO.File]::Delete($left)}
                        }
                        throw
                    } finally {if (!$script:sharedPickup) {$pickup.Dispose()}}
                } finally {$mail.Dispose();if ([IO.Directory]::Exists($temp)){[IO.Directory]::Delete($temp,$true)}}
            } finally {$mail.Dispose()}
        }
        40 { $ext="vcf"; $item.SaveAs((Join-Path $out ($name+'.vcf')),6) }
        26 { $ext="ics"; $item.SaveAs((Join-Path $out ($name+'.ics')),8) }
        48 {
            $ext="ics"
            $subject=([string]$item.Subject).Replace('\','\\').Replace(',','\,').Replace(';','\;').Replace([Environment]::NewLine,'\n')
            $status=if($item.Complete){'COMPLETED'}else{'NEEDS-ACTION'}
            $lines=@('BEGIN:VCALENDAR','VERSION:2.0','PRODID:-//Sioni//DE','BEGIN:VTODO',('UID:'+$item.EntryID),('SUMMARY:'+$subject),('STATUS:'+$status))
            if($item.DueDate -and $item.DueDate.Year -lt 4500){$lines+=('DUE;VALUE=DATE:'+$item.DueDate.ToString('yyyyMMdd'))}
            [IO.File]::WriteAllLines((Join-Path $out ($name+'.ics')),($lines+@('END:VTODO','END:VCALENDAR')),$utf)
        }
    }
    if ($ext -and $script:ready) {
        $relative=$out.Substring($Exchange.Length).Trim([char]92,[char]47).Replace([char]92,[char]47)
        if ($relative) {$relative+='/'}
        $script:ready.WriteLine($relative+$name+'.'+$ext)
        $script:written++
    }
}
$watch=[Diagnostics.Stopwatch]::StartNew()
$lastReport=-1000L
$processed=0L
$written=0L
$expected=0L
$countReliable=$true
$foldersSeen=0
function Report-Import($phase,$folder,[bool]$force=$false) {
    if (!$force -and ($watch.ElapsedMilliseconds-$script:lastReport) -lt 300) {return}
    $script:lastReport=$watch.ElapsedMilliseconds
    if ($script:ready) {$script:ready.Flush()}
    $snapshot=@{phase=$phase;folder=[string]$folder;current=$script:processed;folders=$script:foldersSeen;written=$script:written;sourceBlocked=$script:sourceBlocked;sourceReadErrors=$script:sourceErrors}
    if ($phase -in @('pst-write','pst-verify')) {
        $snapshot.total=$script:expected
        $snapshot.bytesCurrent=$script:pstBytes
        $snapshot.bytesTotal=$script:pstTotalBytes
    }
    if ($phase -eq 'outlook-read' -and $script:countReliable -and $script:expected -ge $script:processed) {$snapshot.total=$script:expected}
    [IO.File]::WriteAllText((Join-Path $Exchange '.sioni-progress'),($snapshot | ConvertTo-Json -Compress),$utf)
}
function Count-OutlookFolder($folder,$out) {
    Check-Cancel
    $script:foldersSeen++
    $script:folderList.Add(@{folder=$folder;out=$out})
    Report-Import 'outlook-scan' $folder.Name
    try {$script:expected+=[long]$folder.Items.Count} catch {$script:countReliable=$false}
    $seq=0
    foreach ($child in $folder.Folders) {
        Check-Cancel
        $seq++
        try {
            $sub=Join-Path $out ([string]$seq)
            [IO.Directory]::CreateDirectory($sub)|Out-Null
            $info=@{name=[string]$child.Name;kind=$folderRoles[[string]$child.EntryID]}
            try {$info.itemType=[int]$child.DefaultItemType} catch {}
            try {$info.containerClass=[string]$child.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/proptag/0x3613001F')} catch {}
            try {
                $isHidden=$child.PropertyAccessor.GetProperty('http://schemas.microsoft.com/mapi/proptag/0x10F4000B')
                if($isHidden){$info.usage='settings'}
            } catch {}
            if($info.containerClass -like 'IPF.Configuration*'){$info.usage='settings'}
            if($info.name -in @('RSS-Feeds','RSS Feeds','RSS-Abonnements','RSS Subscriptions')){$info.usage='rss'}
            [IO.File]::WriteAllText((Join-Path $sub '.sioni-folder.json'),($info | ConvertTo-Json -Compress),$utf)
            Count-OutlookFolder $child $sub
        } catch {Check-Cancel;$script:countReliable=$false;Note-Issue $out (([string]$child.Name)+' · '+$_.Exception.Message)}
    }
}
function Read-OutlookTree($root) {
    $script:folderList=[Collections.Generic.List[object]]::new()
    Report-Import 'outlook-scan' $root.Name $true
    Count-OutlookFolder $root $Exchange
    $script:sharedDir=Join-Path ([IO.Path]::GetTempPath()) ('sioni-pickup-'+[Guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($script:sharedDir)|Out-Null
    $script:sharedPickup=[Net.Mail.SmtpClient]::new()
    $script:sharedPickup.DeliveryMethod=[Net.Mail.SmtpDeliveryMethod]::SpecifiedPickupDirectory
    $script:sharedPickup.PickupDirectoryLocation=$script:sharedDir
    $stream=[IO.FileStream]::new((Join-Path $Exchange '.sioni-ready'),[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::ReadWrite)
    $script:ready=[IO.StreamWriter]::new($stream,$utf,16384)
    try {
        foreach ($entry in $script:folderList) {
            $folder=$entry.folder
            $out=$entry.out
            $label=[string]$folder.Name
            Report-Import 'outlook-read' $label $true
            try {
                foreach ($item in $folder.Items) {
                    Check-Cancel
                    try {Write-OutlookItem $item $out}
                    catch {
                        $exception=$_.Exception
                        $reason=$exception.Message
                        $kind='read'
                        for($cause=$exception;$null -ne $cause;$cause=$cause.InnerException){
                            if(($cause.HResult -band 0xffff) -in @(225,226) -and (($cause.HResult -band 0x7fff0000) -eq 0x00070000)){$kind='blocked';break}
                        }
                        $subject=''
                        try {$subject=[string]$item.Subject} catch {}
                        Note-Issue $out @{kind=$kind;subject=$subject;reason=$reason}
                    } finally {if([Runtime.InteropServices.Marshal]::IsComObject($item)){[void][Runtime.InteropServices.Marshal]::ReleaseComObject($item)}}
                    $script:processed++
                    Report-Import 'outlook-read' $label
                }
            } catch {Check-Cancel;Note-Issue $out ($label+' · '+$_.Exception.Message)}
        }
        Report-Import 'outlook-read' $root.Name $true
        [IO.File]::WriteAllText((Join-Path $Exchange '.sioni-written'),[string]$script:written,$utf)
    } finally {
        $script:ready.Dispose();$script:ready=$null
        $script:sharedPickup.Dispose();$script:sharedPickup=$null
        [IO.Directory]::Delete($script:sharedDir,$true)
        $script:folderList.Clear()
    }
}
function Stop-Import($code) {
    [IO.File]::WriteAllText((Join-Path $Exchange '.sioni-outlook-error'),$code,$utf)
    throw $code
}
try {$app=New-Object -ComObject Outlook.Application} catch {Stop-Import 'application'}
try {$ns=$app.GetNamespace('MAPI')} catch {Stop-Import 'profile'}
if ($Mode -eq 'ImportMsg') {
    Check-Cancel
    $item=$ns.OpenSharedItem($Pst)
    try {
        if ([int]$item.Class -notin @(43,40,26,48)) {Stop-Import 'msg-type'}
        Write-OutlookItem $item $Exchange
    } finally {
        if ($item) {try {$item.Close(1)} catch {}}
    }
    return
}
if ($Mode -eq 'ContactFolders') {
    $choices=[Collections.Generic.List[object]]::new()
    $issues=[Collections.Generic.List[string]]::new()
    function Find-ContactFolders($folder,$storeId,$path) {
        Check-Cancel
        try {
            if ([int]$folder.DefaultItemType -eq 2) {
                $choices.Add(@{id=[string]$folder.EntryID;storeId=$storeId;name=$path})
            }
            foreach($child in $folder.Folders) {Find-ContactFolders $child $storeId ($path+' › '+[string]$child.Name)}
        } catch {Check-Cancel; $issues.Add($path+' · '+$_.Exception.Message)}
    }
    foreach($store in $ns.Stores) {
        Check-Cancel
        try {
            [IO.File]::WriteAllText((Join-Path $Exchange '.sioni-progress'),[string]$store.DisplayName,$utf)
            Find-ContactFolders ($store.GetRootFolder()) ([string]$store.StoreID) ([string]$store.DisplayName)
        } catch {Check-Cancel; $issues.Add(([string]$store.DisplayName)+' · '+$_.Exception.Message)}
    }
    $result=@{folders=$choices.ToArray();issues=$issues.ToArray()}
    [IO.File]::WriteAllText((Join-Path $Exchange 'contact-folders.json'),(ConvertTo-Json -InputObject $result -Depth 5 -Compress),$utf)
    return
}
if ($Mode -eq 'ImportContacts') {
    $selection=[IO.File]::ReadAllText((Join-Path $Exchange 'selection.json'),$utf) | ConvertFrom-Json
    foreach($pick in $selection) {
        Check-Cancel
        try {
            $folder=$ns.GetFolderFromID([string]$pick.id,[string]$pick.storeId)
            if ([int]$folder.DefaultItemType -ne 2) {throw 'Der ausgewählte Ordner ist kein Kontaktordner.'}
            $index=0
            foreach($item in $folder.Items) {
                Check-Cancel
                $index++
                if ($index % 25 -eq 1) {[IO.File]::WriteAllText((Join-Path $Exchange '.sioni-progress'),($folder.Name+' · '+$index),$utf)}
                if ([int]$item.Class -eq 40) {
                    $name=[Guid]::NewGuid().ToString('N')
                    try {$item.SaveAs((Join-Path $Exchange ($name+'.vcf')),6)}
                    catch {Note-Issue $Exchange ($folder.Name+' · '+$_.Exception.Message)}
                } elseif ([int]$item.Class -eq 69) {Note-Issue $Exchange ($folder.Name+' · Eine Outlook-Verteilerliste wurde ausgelassen.')}
            }
        } catch {Check-Cancel; Note-Issue $Exchange $_.Exception.Message}
    }
    return
}
if ($Mode -eq 'Stores') {
    $identities=@{}
    foreach($account in $ns.Accounts){
        try {
            $id=[string]$account.DeliveryStore.StoreID
            $email=([string]$account.SmtpAddress).Trim().ToLowerInvariant()
            if ($id -and $email -like '*@*') {$identities[$id]=@(@($identities[$id])+@($email) | Where-Object {$_} | Select-Object -Unique)}
        } catch {}
    }
    $stores=@(foreach($store in $ns.Stores){
        $id=[string]$store.StoreID
        @{name=[string]$store.DisplayName;id=$id;addresses=@($identities[$id] | Where-Object {$_})}
    })
    [IO.File]::WriteAllText((Join-Path $Exchange 'stores.json'),(ConvertTo-Json -InputObject $stores -Compress),$utf)
    return
}
if ($Mode -eq 'ImportStore') {
    foreach($store in $ns.Stores){
        if ([string]::Equals($store.StoreID,$Pst,[StringComparison]::OrdinalIgnoreCase)){
            Read-FolderRoles $store
            Read-OutlookTree ($store.GetRootFolder())
            return
        }
    }
    throw 'Das ausgewählte Outlook-Postfach ist in diesem Profil nicht mehr geöffnet.'
}
try {$ns.AddStoreEx($Pst,2)} catch {if ($Mode -eq 'Import') {Stop-Import 'open-pst'}; throw}
$root=$null
try {
    foreach($store in $ns.Stores){if ([string]::Equals($store.FilePath,$Pst,[StringComparison]::OrdinalIgnoreCase)){$root=$store.GetRootFolder();break}}
    if (!$root){throw 'PST wurde in Outlook nicht gefunden.'}
    if ($Mode -in @('WriteMailbox','VerifyMailbox')) {Invoke-MailboxCopy $root ([string]$store.StoreID)}
    elseif($Mode -eq 'Import'){Read-FolderRoles $store;Read-OutlookTree $root}
    else {
        $cache=@{}
        foreach($line in [IO.File]::ReadLines((Join-Path $Exchange 'items.jsonl'),$utf)){
            $m=$line | ConvertFrom-Json
            if ($m.path -and ($m.type -eq 'mail' -or $m.type -eq 'folder')) {
                $parent=$root
                foreach ($part in $m.path) {
                    $key=([string]$parent.EntryID)+':'+[string]$part
                    if (!$cache.ContainsKey($key)) {
                        try {$cache[$key]=$parent.Folders.Item([string]$part)}
                        catch {$cache[$key]=$parent.Folders.Add([string]$part,6)}
                    }
                    $parent=$cache[$key]
                }
                if ($m.type -eq 'folder') {continue}
                $obj=$parent.Items.Add(0)
            } else {
            $name=switch ($m.type){'mail'{[string]$m.folder} 'contacts'{'Kontakte'} 'events'{'Kalender'} 'tasks'{'Aufgaben'}}
            $name=($name -replace '[/\\]',' · ');$cls=switch($m.type){'mail'{6} 'contacts'{10} 'events'{9} 'tasks'{13}}
            $key=([string]$cls)+':'+$name
            if(!$cache.ContainsKey($key)){try{$cache[$key]=$root.Folders.Item($name)}catch{$cache[$key]=$root.Folders.Add($name,$cls)}}
            $obj=$cache[$key].Items.Add()
            }
            switch($m.type){
                'mail' {$obj.Subject=$m.subject;$obj.To=$m.recipient;$obj.CC=$m.cc;if($m.body_html){$obj.HTMLBody=$m.body_html}else{$obj.Body=$m.body_text}
                    foreach($at in $m.attachments){[void]$obj.Attachments.Add($at.path,1,1,$at.filename)}
                    $obj.UnRead=[bool]$m.unread;$obj.Categories=$m.category
                    if ($null -ne $m.sioniFavorite) {
                        $obj.PropertyAccessor.SetProperty('http://schemas.microsoft.com/mapi/string/{00020329-0000-0000-C000-000000000046}/SioniMailFavoriteV1', [string]($m.sioniFavorite | ConvertTo-Json -Compress -Depth 4))
                    }
                    foreach($kv in @(@('0x1035001F',$m.message_id),@('0x0C1A001F',$m.sender_name),@('0x0C1F001F',$m.sender))){if($kv[1]){$obj.PropertyAccessor.SetProperty(('http://schemas.microsoft.com/mapi/proptag/'+$kv[0]),[string]$kv[1])}}
                    if($m.date){$obj.PropertyAccessor.SetProperty('http://schemas.microsoft.com/mapi/proptag/0x0E060040',([datetime]$m.date).ToUniversalTime())}
                }
                'contacts' {
                    $obj.FullName=$m.name
                    $emails=@(@($m.home_email,$m.work_email)+@($m.other_emails) | Where-Object {$_} | Select-Object -Unique)
                    if ($emails.Count -gt 0) {$obj.Email1Address=[string]$emails[0]}
                    if ($emails.Count -gt 1) {$obj.Email2Address=[string]$emails[1]}
                    if ($emails.Count -gt 2) {$obj.Email3Address=[string]$emails[2]}
                    $obj.CompanyName=$m.company
                    $obj.JobTitle=$m.job_title
                    $obj.Department=$m.department
                    $obj.Title=$m.honorific
                    $obj.HomeTelephoneNumber=$m.phone
                    $obj.MobileTelephoneNumber=$m.mobile
                    $obj.BusinessTelephoneNumber=$m.work_phone
                    $obj.HomeAddressStreet=(@($m.home_street,$m.home_extra) | Where-Object {$_}) -join "`r`n"
                    $obj.HomeAddressCity=$m.home_city
                    $obj.HomeAddressPostalCode=$m.home_zip
                    $obj.HomeAddressState=$m.home_region
                    $obj.HomeAddressCountry=$m.home_country
                    $obj.HomeAddressPostOfficeBox=$m.home_box
                    $obj.BusinessAddressStreet=(@($m.work_street,$m.work_extra) | Where-Object {$_}) -join "`r`n"
                    $obj.BusinessAddressCity=$m.work_city
                    $obj.BusinessAddressPostalCode=$m.work_zip
                    $obj.BusinessAddressState=$m.work_region
                    $obj.BusinessAddressCountry=$m.work_country
                    $obj.BusinessAddressPostOfficeBox=$m.work_box
                    if ($m.birthday -match '^\d{4}-\d{2}-\d{2}$') {$obj.Birthday=[datetime]::ParseExact($m.birthday,'yyyy-MM-dd',[cultureinfo]::InvariantCulture)}
                    $obj.Body=$m.notes
                    if ($emails.Count -gt 3) {$obj.Body+=("`r`nWeitere E-Mail-Adressen: "+(($emails | Select-Object -Skip 3) -join ', '))}
                }
                'events' {$obj.Subject=$m.title;$obj.Start=[datetime]$m.start;if($m.end){$obj.End=[datetime]$m.end};$obj.AllDayEvent=[bool]$m.all_day;$obj.Location=$m.location;$obj.Body=$m.description}
                'tasks' {$obj.Subject=$m.title;if($m.due){$obj.DueDate=[datetime]$m.due};$obj.Complete=[bool]$m.done}
            }
            $obj.Save()
        }
    }
} finally {if($root){$ns.RemoveStore($root)}}

