using System;
using System.Collections.Generic;
using System.Linq;
using Newtonsoft.Json.Linq;
using VideoOS.Platform;
using VideoOS.Platform.Data;

namespace OpenXClient.Mip
{
    /// <summary>
    /// An export in the XProtect format (Milestone's database, with signature and password), written by the library's
    /// DBExporter into a folder openxclient.exe names. One export a process, as the user whose token it was connected with.
    /// </summary>
    internal static class Export
    {
        private static DBExporter _running;
        private static JObject _ended;

        internal static JObject Start(JObject with)
        {
            if (_running != null) throw new InvalidOperationException("An export is being written already.");
            _ended = null;
            var missing = new JArray();
            var cameras = Items(with["cameras"], Kind.Camera, missing);
            var microphones = Items(with["microphones"], Kind.Microphone, missing);
            if (cameras.Count == 0) return new JObject { ["started"] = false, ["missing"] = missing };
            var export = new DBExporter(true) { Path = (string)with["folder"], CameraList = cameras, AudioList = microphones };
            export.Init();
            var password = (string)with["password"];
            if (!string.IsNullOrEmpty(password))
            {
                export.Encryption = true;
                export.EncryptionStrength = EncryptionStrength.AES256;
                export.Password = password;
            }
            export.SignExport = (bool?)with["sign"] ?? false;
            export.PreventReExport = (bool?)with["noReExport"] ?? false;
            export.IncludeBookmarks = (bool?)with["bookmarks"] ?? false;
            bool started;
            try
            {
                started = export.StartExport(Moment((long)with["from"]), Moment((long)with["to"]));
            }
            catch (Exception)
            {
                End(export);
                throw;
            }
            if (!started)
            {
                var why = export.LastErrorString;
                End(export);
                throw new InvalidOperationException(string.IsNullOrWhiteSpace(why) ? "The export did not start." : why);
            }
            _running = export;
            return new JObject { ["started"] = true, ["missing"] = missing };
        }

        /// <summary>How far it is. Once it has ended (progress 100, or an error) the library is closed and the last answer stays.</summary>
        internal static JObject Status()
        {
            if (_running == null) return _ended ?? throw new InvalidOperationException("No export was started.");
            var progress = _running.Progress;
            // An error ends it whatever the progress says, as in Milestone's own export sample (ExportSample, `lastError > 0`).
            var status = new JObject { ["progress"] = progress, ["ended"] = progress >= 100 || progress < 0 || _running.LastError > 0 };
            if (!(bool)status["ended"]) return status;
            status["error"] = _running.LastError;
            status["said"] = _running.LastErrorString;
            // 1: not everything was exported; 2: the video was coded anew (a privacy mask).
            status["warning"] = _running.LastWarning;
            status["signatures"] = _running.SignErrorsDetected;
            End(_running);
            _running = null;
            _ended = status;
            return status;
        }

        internal static JObject Cancel()
        {
            if (_running != null)
            {
                try { _running.Cancel(); } catch (Exception) { /* it is ended below */ }
                End(_running);
                _running = null;
            }
            _ended = null;
            return new JObject();
        }

        private static void End(DBExporter export)
        {
            try { export.EndExport(); } catch (Exception) { /* nothing was started */ }
            try { export.Close(); } catch (Exception) { /* it ends anyway */ }
        }

        private static DateTime Moment(long ms) => new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddMilliseconds(ms);

        /// <summary>The devices by their ids, as the signed-in user sees them; one that user does not see is named in `missing`.</summary>
        private static List<Item> Items(JToken ids, Guid kind, JArray missing)
        {
            var items = new List<Item>();
            foreach (var id in (ids as JArray ?? new JArray()).Select(i => (string)i))
            {
                var item = Guid.TryParse(id, out var guid) ? Configuration.Instance.GetItem(guid, kind) : null;
                if (item == null) missing.Add(id); else items.Add(item);
            }
            return items;
        }
    }
}
