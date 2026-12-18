param([string]$SetId = "", [string]$Flow = "capture")
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class AudioDefault {
    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    private class MMDeviceEnumeratorComObject { }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceEnumerator {
        int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection devices);
        int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice endpoint);
        int GetDevice(string id, out IMMDevice device);
        int RegisterEndpointNotificationCallback(IntPtr client);
        int UnregisterEndpointNotificationCallback(IntPtr client);
    }
    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceCollection {
        int GetCount(out int count);
        int Item(int index, out IMMDevice device);
    }
    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDevice {
        int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
        int OpenPropertyStore(int access, out IPropertyStore store);
        int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
        int GetState(out int state);
    }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPropertyStore {
        int GetCount(out int count);
        int GetAt(int index, out PROPERTYKEY key);
        int GetValue(ref PROPERTYKEY key, out PROPVARIANT value);
        int SetValue(ref PROPERTYKEY key, ref PROPVARIANT value);
        int Commit();
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct PROPERTYKEY { public Guid fmtid; public int pid; }
    [StructLayout(LayoutKind.Explicit)]
    private struct PROPVARIANT {
        [FieldOffset(0)] public short vt;
        [FieldOffset(8)] public IntPtr pointerValue;
    }
    [ComImport, Guid("f8679f50-850a-41cf-9c72-430f290290c8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPolicyConfig {
        int GetMixFormat(string pszDeviceName, IntPtr ppFormat);
        int GetDeviceFormat(string pszDeviceName, bool bDefault, IntPtr ppFormat);
        int ResetDeviceFormat(string pszDeviceName);
        int SetDeviceFormat(string pszDeviceName, IntPtr pEndpointFormat, IntPtr MixFormat);
        int GetProcessingPeriod(string pszDeviceName, bool bDefault, IntPtr pmftDefaultPeriod, IntPtr pmftMinimumPeriod);
        int SetProcessingPeriod(string pszDeviceName, IntPtr pmftPeriod);
        int GetShareMode(string pszDeviceName, IntPtr pMode);
        int SetShareMode(string pszDeviceName, IntPtr mode);
        int GetPropertyValue(string pszDeviceName, bool bFxStore, IntPtr key, IntPtr pv);
        int SetPropertyValue(string pszDeviceName, bool bFxStore, IntPtr key, IntPtr pv);
        int SetDefaultEndpoint(string pszDeviceName, int role);
        int SetEndpointVisibility(string pszDeviceName, bool bVisible);
    }
    [ComImport, Guid("870af99c-171d-4f9e-af0d-e63df40c2bc9")]
    private class PolicyConfigClient { }

    private static PROPERTYKEY PKEY_FriendlyName = new PROPERTYKEY {
        fmtid = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"), pid = 14
    };

    private static string FriendlyName(IMMDevice device) {
        IPropertyStore store;
        device.OpenPropertyStore(0, out store);
        PROPERTYKEY key = PKEY_FriendlyName;
        PROPVARIANT value;
        store.GetValue(ref key, out value);
        return Marshal.PtrToStringUni(value.pointerValue) ?? "";
    }

    public static string List(int flow) {
        var enumerator = (IMMDeviceEnumerator)new MMDeviceEnumeratorComObject();
        IMMDeviceCollection all;
        enumerator.EnumAudioEndpoints(flow, 1, out all);
        int count;
        all.GetCount(out count);
        var lines = new System.Collections.Generic.List<string>();
        for (int i = 0; i < count; i++) {
            IMMDevice d;
            all.Item(i, out d);
            string id;
            d.GetId(out id);
            lines.Add(id + "|" + FriendlyName(d));
        }
        IMMDevice def;
        enumerator.GetDefaultAudioEndpoint(flow, 0, out def);
        string defId;
        def.GetId(out defId);
        lines.Add("DEFAULT|" + defId + "|" + FriendlyName(def));
        return string.Join("\n", lines.ToArray());
    }

    public static void SetDefault(string id) {
        var policy = (IPolicyConfig)new PolicyConfigClient();
        int hr = policy.SetDefaultEndpoint(id, 0);
        if (hr != 0) throw new Exception("SetDefaultEndpoint hr=" + hr);
        hr = policy.SetDefaultEndpoint(id, 1);
        if (hr != 0) throw new Exception("SetDefaultEndpoint(1) hr=" + hr);
        hr = policy.SetDefaultEndpoint(id, 2);
        if (hr != 0) throw new Exception("SetDefaultEndpoint(2) hr=" + hr);
    }
}
'@
if ($SetId -ne "") {
    [AudioDefault]::SetDefault($SetId)
    Write-Output "set default: $SetId"
}
$flowId = if ($Flow -eq "render") { 0 } else { 1 }
[AudioDefault]::List($flowId)
