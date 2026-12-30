using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Text;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;

namespace OpenXClient.Mip
{
    /// <summary>
    /// A child process of openxclient.exe (src\subservice.rs, src\mip.rs). JSON-RPC 2.0, one message a line: requests on
    /// stdin, answers and what it says by itself on stdout. Nothing else may write to stdout. The end of stdin ends it.
    /// </summary>
    internal static class Program
    {
        private const int Protocol = 1;
        private static readonly Encoding Utf8 = new UTF8Encoding(false);
        private static readonly object Gate = new object();
        private static StreamWriter _out;
        private static readonly HashSet<string> Missing = new HashSet<string>();

        private static void Main()
        {
            _out = new StreamWriter(Console.OpenStandardOutput(), Utf8) { NewLine = "\n" };
            Console.SetOut(Console.Error); // what a library prints is no message
            AppDomain.CurrentDomain.AssemblyResolve += SayWhatIsMissing;
            // Without this Windows Error Reporting holds the process for seconds. The message of the exception may name somebody: its kind and place do.
            AppDomain.CurrentDomain.UnhandledException += (sender, e) =>
            {
                var what = e.ExceptionObject as Exception;
                Console.Error.WriteLine("unhandled " + what?.GetType().Name + " " + what?.StackTrace?.Replace("\r", "").Replace("\n", " | "));
                Environment.Exit(3);
            };
            var input = new StreamReader(Console.OpenStandardInput(), Utf8);
            string line;
            while ((line = input.ReadLine()) != null) Answer(line);
            Milestone.Close();
            // Threads of the library may still run: they do not keep the process.
            Environment.Exit(0);
        }

        private static void Answer(string line)
        {
            JToken id = null;
            JObject answer;
            try
            {
                var asked = JObject.Parse(line);
                id = asked["id"];
                answer = new JObject { ["jsonrpc"] = "2.0", ["id"] = id, ["result"] = Run((string)asked["method"], asked["params"] as JObject ?? new JObject()) };
            }
            catch (Exception e)
            {
                answer = new JObject { ["jsonrpc"] = "2.0", ["id"] = id, ["error"] = new JObject { ["code"] = -32000, ["message"] = Why(e) } };
            }
            Send(answer);
        }

        /// <summary>The methods there are. No "send any message": a message can move a camera or start a recording.</summary>
        private static JToken Run(string method, JObject with)
        {
            switch (method)
            {
                case "hello": return new JObject { ["protocol"] = Protocol, ["version"] = Version() };
                case "connect": return Milestone.Connect(new Uri((string)with["server"]), (string)with["token"], (bool?)with["untrusted"] ?? false, (string)with["use"] == "export");
                case "token": Milestone.Renew((string)with["token"]); return new JObject();
                case "online.list": return Online.List();
                case "export.start": return Export.Start(with);
                case "export.status": return Export.Status();
                case "export.end": return Export.Close();
                case "export.cancel": return Export.Cancel();
                default: throw new ArgumentException("There is no such method.");
            }
        }

        private static string Version() =>
            typeof(Program).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion ?? "";

        /// <summary>The library often says nothing in the message: then the kind of the exception is what there is.</summary>
        private static string Why(Exception e)
        {
            while (e is TargetInvocationException || e is TypeInitializationException) { if (e.InnerException == null) break; e = e.InnerException; }
            var kind = e.GetType().Name;
            return string.IsNullOrWhiteSpace(e.Message) ? kind : kind + ": " + e.Message;
        }

        internal static void Tell(string method, JObject with = null)
        {
            var message = new JObject { ["jsonrpc"] = "2.0", ["method"] = method };
            if (with != null) message["params"] = with;
            Send(message);
        }

        internal static void Log(string level, string text) => Tell("log", new JObject { ["level"] = level, ["text"] = text });

        private static void Send(JObject message)
        {
            var line = message.ToString(Formatting.None);
            lock (Gate)
            {
                try { _out.WriteLine(line); _out.Flush(); }
                catch (IOException) { Environment.Exit(1); } // nobody reads any more
            }
        }

        /// <summary>Only the files of files.txt are shipped. One the library asks for and does not get is said by name.</summary>
        private static Assembly SayWhatIsMissing(object sender, ResolveEventArgs asked)
        {
            var name = new AssemblyName(asked.Name).Name;
            if (name.EndsWith(".resources") || name.EndsWith(".XmlSerializers")) return null; // there need be none
            lock (Missing) { if (!Missing.Add(name)) return null; }
            Log("warn", "a file is not there: " + name + ".dll");
            return null;
        }
    }
}
