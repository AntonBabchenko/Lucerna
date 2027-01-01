# Check the Authenticode signature of one file. Windows only; release.yml runs it
# on every file that came back from SignPath, and again on the installer that is
# about to be published.
#
#   release-signing  trusted by Windows, by the expected publisher, timestamped
#   test-signing     signed and intact; the test certificate is not trusted
#
# A timestamp is required because without one the signature stops being valid on
# the day the certificate expires.
param(
    [Parameter(Mandatory)] [string] $Path,
    [Parameter(Mandatory)] [ValidateSet('test-signing', 'release-signing')] [string] $Mode,
    [Parameter(Mandatory)] [string] $ProductVersion,
    [string] $Publisher = 'SignPath Foundation'
)
$ErrorActionPreference = 'Stop'

$file = Get-Item -LiteralPath $Path
$version = ([string] $file.VersionInfo.ProductVersion).Trim()
if ($version -ne $ProductVersion) {
    throw "$($file.Name): product version is '$version', expected '$ProductVersion'"
}

$signature = Get-AuthenticodeSignature -LiteralPath $file.FullName
if ($null -eq $signature.SignerCertificate) {
    throw "$($file.Name): not signed ($($signature.Status))"
}
$signer = $signature.SignerCertificate.GetNameInfo('SimpleName', $false)

if ($Mode -eq 'release-signing') {
    if ($signature.Status -ne 'Valid') {
        throw "$($file.Name): signature is $($signature.Status): $($signature.StatusMessage)"
    }
    if ($signer -cne $Publisher) {
        throw "$($file.Name): signed by '$signer', expected '$Publisher'"
    }
    if ($null -eq $signature.TimeStamperCertificate) {
        throw "$($file.Name): the signature has no timestamp"
    }
}
elseif ($signature.Status -notin 'Valid', 'UnknownError', 'NotTrusted') {
    # An untrusted root is reported as UnknownError or NotTrusted. A changed file
    # is HashMismatch, and that is a failure with any certificate.
    throw "$($file.Name): signature is $($signature.Status): $($signature.StatusMessage)"
}

Write-Output "$($file.Name) ${version}: signed by '$signer' ($($signature.Status), $Mode)"
