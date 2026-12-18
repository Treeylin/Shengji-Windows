"""Build a text-only long meeting in a new file. Never pass expected to a model."""
import argparse,json,pathlib
def make(minutes):
    assert minutes in (30,75,120)
    people=['许宁','林晨','陈宇','周蕾']
    n=minutes*12
    positions={2+i*(n-12)//29:i+1 for i in range(30)}
    rows=[]
    tasks={}
    for i in range(n):
        name=people[(i+1)%4]
        text=['我们继续看这一页。','新版的说明已经清楚了。','还有不同看法吗？','这个问题先讨论，不下结论。','上次的样件已经收到。'][i%5]
        if i in positions:
            num=positions[i]
            who=people[i%4]
            day=['周二','周三','周四','周五'][num%4]
            text=f'第{num:02d}组样件由{who}负责，{day}寄出。'
            tasks[str(num)]=dict(owner=who,due=day,refs=[i+1])
        if i==n-6:
            text='取消第03组的寄件安排，不再寄出。'
            del tasks['3']
        if i==n-2:
            name='陈宇'
            text='第01组改由周蕾负责，下周一寄出，原来的安排取消。'
            tasks['1'].update(owner='周蕾',due='下周一')
            tasks['1']['refs'].append(i+1)
        rows.append(dict(ordinal=i+1,speaker=name,startMs=5000*i,endMs=5000*i+4600,text=text))
    return dict(minutes=minutes,segments=rows,expected=dict(active=tasks,cancelled=['3']))
if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--minutes',type=int,choices=[30,75,120],required=True)
    p.add_argument('--out',type=pathlib.Path,required=True)
    a=p.parse_args()
    with a.out.open('x',encoding='utf-8')as f:json.dump(make(a.minutes),f,ensure_ascii=False,indent=2)
