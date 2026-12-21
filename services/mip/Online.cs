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
        private static readonly TimeSpan AnswerWithin = TimeSpan.FromSeconds(8);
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
            return new JObject { ["clients"] = clients };
        }

        private static JArray Read(object data) => new JArray((data as IEnumerable ?? new object[0]).OfType<EndPointIdentityData>().Select(client => new JObject
        {
            ["name"] = client.IdentityName,
            ["type"] = client.EndPointFQID?.ServerId?.ServerType,
            ["endpoint"] = client.EndPointFQID?.ObjectId.ToString(),
        }));
    }
}
