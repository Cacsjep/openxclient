using System;
using System.Net;
using Newtonsoft.Json.Linq;
using VideoOS.Platform;
using VideoOS.Platform.Messaging;
using VideoOS.Platform.SDK.OAuth;
using Sdk = VideoOS.Platform.SDK.Environment;

namespace OpenXClient.Mip
{
    /// <summary>The login at the management server, with the token openxclient.exe hands over, and the message channel to its Event Server (not for an export).</summary>
    internal static class Milestone
    {
        private static readonly TimeSpan RegisterWithin = TimeSpan.FromSeconds(20);
        private static ManualMipTokenCache _token;
        private static ServerId _server;

        internal static MessageCommunication Messages { get; private set; }

        internal static JObject Connect(Uri server, string token, bool untrusted, bool export)
        {
            if (_token != null) throw new InvalidOperationException("Connected already.");
            // As the connection of OpenXClient says ("Accept untrusted certificates"); else Windows decides.
            if (untrusted) ServicePointManager.ServerCertificateValidationCallback = (sender, certificate, chain, errors) => true;
            Sdk.Initialize();
            // An export is written by a process of its own, as its user: it needs the export part and no messages.
            if (export) VideoOS.Platform.SDK.Export.Environment.Initialize();
            _token = new ManualMipTokenCache(token);
            var encrypted = server.Scheme == Uri.UriSchemeHttps;
            Sdk.AddServerOAuth(encrypted, server, _token, true);
#pragma warning disable 618 // The newer one registers an integration in the system; this one only signs in.
            Sdk.Login(server, true);
#pragma warning restore 618
            if (!Sdk.IsLoggedIn(server)) throw new InvalidOperationException("The management server did not take the login.");
            if (export) return new JObject();
            _server = EnvironmentManager.Instance.MasterSite.ServerId;
            MessageCommunicationManager.Start(_server);
            Messages = MessageCommunicationManager.Get(_server);
            Online.Register(RegisterWithin);
            return new JObject();
        }

        internal static void Renew(string token)
        {
            if (_token == null) throw new InvalidOperationException("Not connected.");
            _token.UpdateAccessToken(token);
        }

        internal static void Close()
        {
            if (_token == null) return;
            try { if (_server != null) MessageCommunicationManager.Stop(_server); } catch (Exception) { /* it ends anyway */ }
            try { Sdk.Logout(); } catch (Exception) { /* it ends anyway */ }
        }
    }
}
