# Обновление подробного журнала из локального Git без обращения к сети.
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $oldEncoding = [Console]::OutputEncoding
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $lines = git -c core.quotepath=false -c i18n.logOutputEncoding=utf-8 log --all --topo-order --reverse --decorate=short '--decorate-refs=refs/tags/*' '--format=commit %H%n%aI %D%n%B' --stat=160 --stat-count=99999 --no-color --no-ext-diff
    if ($LASTEXITCODE -or !$lines) { throw 'Не удалось прочитать Git' }
    $ids = git rev-list --all
    if ($LASTEXITCODE -or !$ids) { throw 'Не удалось сверить историю Git' }
    $found = $lines -match '^commit [0-9a-f]{40,64}$' -replace '^commit ',''
    if (Compare-Object @($ids) @($found)) { throw 'Список коммитов изменился, повторите запуск' }
    $clean = foreach ($line in $lines) { $line.TrimEnd() }
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'GIT-HISTORY.txt'),($clean -join "`n").TrimEnd()+"`n",[Text.UTF8Encoding]::new($false))
    "Коммитов в журнале: $($found.Count)"
} finally {
    [Console]::OutputEncoding = $oldEncoding
    Pop-Location
}
