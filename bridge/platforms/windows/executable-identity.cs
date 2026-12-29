// One selected image per helper invocation. Never compare only the basename or
// the spelling of a module path: a WindowsApps package may be a junction.
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

sealed class ExecutableIdentity {
    [StructLayout(LayoutKind.Sequential)]
    struct FileId {
        public ulong Volume, Low, High; // FILE_ID_INFO, including the full FILE_ID_128
        public bool Same(FileId other) {
            return Volume==other.Volume && Low==other.Low && High==other.High;
        }
    }
    const int FileIdInfo=18;
    const uint QueryLimitedInformation=0x1000;
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)]
    static extern SafeFileHandle CreateFile(string name,uint access,FileShare share,IntPtr security,
                                            FileMode mode,uint attributes,IntPtr template);
    [DllImport("kernel32.dll")]
    static extern bool GetFileInformationByHandleEx(SafeFileHandle file,int info,out FileId id,int size);
    [DllImport("kernel32.dll")]
    static extern SafeProcessHandle OpenProcess(uint access,bool inherit,int pid);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)]
    static extern bool QueryFullProcessImageName(SafeProcessHandle process,int flags,StringBuilder name,ref int length);

    readonly string path;
    readonly FileId selected;
    readonly bool valid;
    public ExecutableIdentity(string path) {
        this.path=path;
        valid=Read(path,out selected);
    }

    static bool Read(string name,out FileId id) {
        id=new FileId();
        // File IDs are scoped to a volume. Do not open UNC/device names or
        // accept an alternate data stream as the running executable.
        string local=name.StartsWith(@"\\?\",StringComparison.Ordinal)?name.Substring(4):name;
        if(local.Length<3 || !Char.IsLetter(local[0]) || local[1]!=':' || local[2]!='\\' ||
           local.IndexOf(':',2)>=0 || new DriveInfo(local.Substring(0,3)).DriveType==DriveType.Network)return false;
        // Follow reparse points. Metadata access only, with no lock on updates.
        using(var file=CreateFile(name,0,FileShare.ReadWrite|FileShare.Delete,IntPtr.Zero,FileMode.Open,0,IntPtr.Zero)) {
            return !file.IsInvalid && GetFileInformationByHandleEx(file,FileIdInfo,out id,Marshal.SizeOf(typeof(FileId)))
                && (id.Low!=0 || id.High!=0);
        }
    }

    public bool Matches(Process process) {
        if(!valid || process.HasExited)return false;
        // MainModule.FileName can keep the original alias even after it has
        // been repointed. Ask the kernel for the image and recheck both files.
        using(var handle=OpenProcess(QueryLimitedInformation,false,process.Id)) {
            var image=new StringBuilder(32768);
            int length=image.Capacity;
            FileId running,current;
            return !handle.IsInvalid && QueryFullProcessImageName(handle,0,image,ref length)
                && Read(image.ToString(),out running) && selected.Same(running)
                && Read(path,out current) && selected.Same(current) && !process.HasExited;
        }
    }
}
