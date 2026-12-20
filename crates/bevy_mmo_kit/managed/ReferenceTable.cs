using System.Collections.Generic;
using System.IO;

static partial class GameData {
    public static IEnumerable<Dictionary<string,string>> Table(string path) {
        foreach(string line in File.ReadLines(path)){
            var v=line.Split('\t');
            if(v[0]!="ID")continue;
            var row=new Dictionary<string,string>();
            for(int i=0;i+1<v.Length;i+=2)row[v[i]]=v[i+1];
            yield return row;
        }
    }
}
