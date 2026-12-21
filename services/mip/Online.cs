using System;
using System.Collections;
using System.Collections.Concurrent;
using System.Linq;
using Newtonsoft.Json.Linq;
using VideoOS.Platform.Messaging;

namespace OpenXClient.Mip
{
    /// <summary>Who is connected to the Event Server: "WhoAreOnlineRequest" of MIP messaging.</summary>
    internal static class Online
    {
        private static readonly TimeSpan AnswerWithin = TimeSpan.FromSeconds(6);
        private static readonly BlockingCollection<JArray> Answers = new BlockingCollection<JArray>(16);

        internal static void Register(TimeSpan within)
        {
            var list = new CommunicationIdFilter(MessageCommunication.WhoAreOnlineResponse);
            var changed = new CommunicationIdFilter(MessageCommunication.EndPointTableChangedIndication);
            Milestone.Messages.RegisterCommunicationFilter((message, to, from) => { Answers.TryAdd(Read(message.Data)); return null; }, list);
            Milestone.Messages.RegisterCommunicationFilter((message, to, from) => { Program.Tell("online.changed"); return null; }, changed);
            Milestone.Messages.WaitForCommunicationFilterRegistration(list, within);
            Milestone.Messages.WaitForCommunicationFilterRegistration(changed, within);
        }

        internal static JObject List()
        {
            if (Milestone.Messages == null) throw new InvalidOperationException("Not connected.");
            while (Answers.TryTake(out _)) { } // the late answer to an earlier question
            Milestone.Messages.TransmitMessage(new Message(MessageCommunication.WhoAreOnlineRequest), null, null, null);
            if (!Answers.TryTake(out var clients, AnswerWithin)) throw new TimeoutException("The Event Server did not answer.");
            if (clients.Count == 0) throw new InvalidOperationException("The Event Server named nobody, not even this program."); // we are in it ourselves
            var people = clients.Where(c => (string)c["type"] == "SmartClient" || (string)c["type"] == "Administration").ToList();
            var ipv4 = Addresses.InIPv4(people.Select(c => AddressIn((string)c["name"])).Where(a => a != null));
            foreach (var one in people)
            {
                var address = AddressIn((string)one["name"]);
                if (address != null && ipv4.TryGetValue(address, out var found)) one["ipv4"] = found;
            }
            return new JObject { ["clients"] = clients };
        }

        /// <summary>Milestone's name of an entry is "name  (address)", with two spaces (mip.rs reads it the same way).</summary>
        private static string AddressIn(string name)
        {
            var at = name?.IndexOf("  (", StringComparison.Ordinal) ?? -1;
            return at < 0 || !name.EndsWith(")") ? null : name.Substring(at + 3, name.Length - at - 4).Split(' ')[0];
        }

        private static JArray Read(object data) => new JArray((data as IEnumerable ?? new object[0]).OfType<EndPointIdentityData>().Select(client => new JObject
        {
            ["name"] = client.IdentityName,
            ["type"] = client.EndPointFQID?.ServerId?.ServerType,
        }));
    }
}
