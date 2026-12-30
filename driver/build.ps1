# Compile and test only. Keep toolchains and unsigned images under target/.
[CmdletBinding()]
param([switch]$Restore)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$version='10.0.26100.6584'
$sdk='10.0.26100.0'
$name='microsoft.windows.wdk.x64'
$hash='C393D03DFB640B5C92F546B32F6770EF68CD3AAF691956E7D66D8E2C28A1B55E'
$cache="$root/target/toolchain"
$wdk="$cache/wdk"
$zip="$cache/$name.$version.nupkg"
$build="$root/target/driver-x64"
[void][IO.Directory]::CreateDirectory($build)
if (!(Test-Path $zip)) {
    if (!$Restore) {throw 'Supply the pinned WDK package or explicitly request -Restore'}
    [void][IO.Directory]::CreateDirectory($cache)
    Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$name/$version/$name.$version.nupkg" -OutFile $zip
}
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $hash) {throw 'Unexpected WDK package'}
if (!(Test-Path $wdk)) {
    dotnet nuget verify $zip --all
    if ($LASTEXITCODE) {throw 'NuGet signature verification failed'}
    [IO.Compression.ZipFile]::ExtractToDirectory($zip,$wdk)
}
$roots=@([Environment]::GetFolderPath('ProgramFiles'),[Environment]::GetFolderPath('ProgramFilesX86'))
$paths=$roots | ForEach-Object {Join-Path $_ 'Microsoft Visual Studio/*/*/VC/Tools/MSVC/*/bin/Hostx64/x64/cl.exe'}
$compiler=Get-ChildItem -Path $paths -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if(!$compiler){throw 'Install MSVC x64 build tools on the build machine'}
$bin=$compiler.Directory.FullName
$vc=$compiler.Directory.Parent.Parent.Parent.FullName
$kits=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits/10'
$include="$kits/Include/$sdk"
$lib="$kits/Lib/$sdk"
$km="$wdk/c/Include/$sdk/km"
if(!(Test-Path "$include/shared/ks.h") -or !(Test-Path "$km/portcls.h")){throw 'Windows SDK and WDK headers must match'}
Push-Location $build
try {
    $flags=@('/nologo','/W4','/WX','/O2','/std:c++17',"/I$vc/include","/I$include/ucrt","/I$include/shared")
    & "$bin/cl.exe" @flags /EHsc /MT "/I$include/um" /Fe:test_transport.exe "$PSScriptRoot/test_transport.cpp" /link "/libpath:$vc/lib/x64" "/libpath:$lib/ucrt/x64" "/libpath:$lib/um/x64"
    if($LASTEXITCODE){throw 'Host compilation failed'}
    & ./test_transport.exe
    if($LASTEXITCODE){throw 'Transport test failed'}
    & "$bin/cl.exe" @flags /c /kernel /GS /GR- /Zl /Gz /Gy /Oi /D_AMD64_ /DAMD64 /D_WIN64 /D_WIN32_WINNT=0x0A00 /DNTDDI_VERSION=0x0A000008 "/I$km" "/I$km/crt" "$PSScriptRoot/adapter.cpp"
    if($LASTEXITCODE){throw 'Kernel compilation failed'}
    & "$bin/link.exe" /nologo /driver /subsystem:native /machine:x64 /entry:GsDriverEntry /nodefaultlib /dynamicbase /nxcompat /integritycheck /opt:ref /opt:icf /release /out:RustMixer.sys "/libpath:$wdk/c/Lib/$sdk/km/x64" "/libpath:$lib/um/x64" adapter.obj ntoskrnl.lib hal.lib portcls.lib ksguid.lib uuid.lib bufferoverflowfastfailk.lib
    if($LASTEXITCODE){throw 'Kernel link failed'}
    $image=Get-Item RustMixer.sys
    $headers=& "$bin/dumpbin.exe" /headers $image.FullName
    if($LASTEXITCODE -or !($headers -match '8664 machine') -or !($headers -match '1 subsystem ')){
        throw 'Expected an AMD64 native image'
    }
    $imports=& "$bin/dumpbin.exe" /imports $image.FullName
    if($LASTEXITCODE){throw 'Cannot inspect imports'}
    foreach($symbol in 'PcInitializeAdapterDriver','PcAddAdapterDevice','PcRegisterSubdevice','PcRegisterPhysicalConnection','PcNewRegistryKey'){
        if(!($imports -match "\s$symbol$")){throw "Missing PortCls import $symbol"}
    }
    if((Get-AuthenticodeSignature $image.FullName).Status -ne 'NotSigned'){throw 'Expected an unsigned development image'}
    "Host transport checks passed. Unsigned x64 image: $($image.Length) bytes."
} finally {
    Pop-Location
}
