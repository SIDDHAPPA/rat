"""Makes the file that VS Code installs: rat-language-VERSION.vsix."""
import json
import os
import zipfile
from xml.sax.saxutils import escape, quoteattr

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = ["package.json", "README.md", "LICENSE", "extension.js", "client.js", "language-configuration.json",
         "syntaxes/rat.tmLanguage.json"]

TYPES = """<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension=".json" ContentType="application/json"/>
  <Default Extension=".vsixmanifest" ContentType="text/xml"/>
  <Default Extension=".js" ContentType="application/javascript"/>
  <Default Extension=".md" ContentType="text/markdown"/>
  <Override PartName="/extension/LICENSE" ContentType="text/plain"/>
</Types>
"""


def manifest(p: dict) -> str:
    return f"""<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id={quoteattr(p["name"])} Version={quoteattr(p["version"])} Publisher={quoteattr(p["publisher"])}/>
    <DisplayName>{escape(p["displayName"])}</DisplayName>
    <Description xml:space="preserve">{escape(p["description"])}</Description>
    <Tags>{escape(",".join(p["keywords"]))}</Tags>
    <Categories>{escape(",".join(p["categories"]))}</Categories>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value={quoteattr(p["engines"]["vscode"])}/>
      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value={quoteattr(",".join(p["extensionKind"]))}/>
      <Property Id="Microsoft.VisualStudio.Services.Links.Source" Value={quoteattr(p["repository"]["url"])}/>
    </Properties>
    <License>extension/LICENSE</License>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code"/>
  </Installation>
  <Dependencies/>
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true"/>
    <Asset Type="Microsoft.VisualStudio.Services.Content.Details" Path="extension/README.md" Addressable="true"/>
    <Asset Type="Microsoft.VisualStudio.Services.Content.License" Path="extension/LICENSE" Addressable="true"/>
  </Assets>
</PackageManifest>
"""


def main() -> str:
    with open(os.path.join(HERE, "package.json"), encoding="utf-8") as f:
        package = json.load(f)
    out = os.path.join(HERE, f"{package['name']}-{package['version']}.vsix")
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("extension.vsixmanifest", manifest(package))
        z.writestr("[Content_Types].xml", TYPES)
        for name in FILES:
            z.write(os.path.join(HERE, name), "extension/" + name)
    return out


if __name__ == "__main__":
    print(main())
